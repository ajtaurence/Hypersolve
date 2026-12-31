//! Going on from the most promising nodes of each length only.

use std::collections::HashSet;

use hypersolve_core::{Cube, Move, N_MOVES};

use super::tables::{index, put_before};
use super::{GoalSolver, Start};

/// Scores this and above are for nodes that can't help.
const HOPELESS: u16 = 1023;

impl GoalSolver {
    /// Goes on from the `width` best nodes of each length, for a sequence shorter than
    /// `best`.
    pub(super) fn beam(
        &self,
        width: usize,
        threads: usize,
        best: usize,
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> Option<Vec<Move>> {
        let mut level = vec![Cube::SOLVED];
        // For each length, which node of the one before each comes from, and the index of the
        // move put before that.
        let mut levels: Vec<Vec<(u32, u8)>> = Vec::new();
        for g in 1..best {
            if stopped() {
                return None;
            }
            let part = level.len().div_ceil(threads);
            let scored: Vec<Scored> = std::thread::scope(|s| {
                let handles: Vec<_> = level
                    .chunks(part)
                    .map(|nodes| s.spawn(move || self.score(nodes, g, best, stopped)))
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().expect("goal worker panicked"))
                    .collect()
            });
            if stopped() {
                return None;
            }
            let mut ends: Vec<(u8, usize)> = scored
                .iter()
                .enumerate()
                .flat_map(|(k, s)| {
                    s.ends
                        .iter()
                        .map(move |&(d, i)| (d, i + k * part * N_MOVES))
                })
                .collect();
            ends.sort_unstable();
            for (n, (d, i)) in ends.into_iter().enumerate() {
                let slow = matches!(self.start, Start::Open(..));
                if (slow || n % 4096 == 4095) && stopped() {
                    return None;
                }
                // From the first move so far to the last one.
                let mut path = vec![put_before(i % N_MOVES)];
                let mut parent = i / N_MOVES;
                let y = path[0].cube().then(&level[parent]);
                for level in levels.iter().rev() {
                    let (before, i) = level[parent];
                    path.push(put_before(usize::from(i)));
                    parent = before as usize;
                }
                path.reverse();
                if let Some(path) = self.finish(&y, d, &mut path) {
                    return Some(path);
                }
            }
            // The scores to keep, best first.
            let mut cut = 0;
            let mut n = 0;
            while cut < HOPELESS && n < width * 2 {
                n += scored
                    .iter()
                    .map(|s| s.counts[usize::from(cut)] as usize)
                    .sum::<usize>();
                cut += 1;
            }
            // Of those with the worst score kept there can be any number.
            let mut excess = n.saturating_sub(width * 2);
            let mut order: Vec<(u16, u32)> = Vec::with_capacity(n - excess);
            for (k, s) in scored.iter().enumerate().rev() {
                for (i, &x) in s.scores.iter().enumerate().rev() {
                    if x + 1 == cut && excess > 0 {
                        excess -= 1;
                    } else if x < cut {
                        order.push((x, (i + k * part * N_MOVES) as u32));
                    }
                }
            }
            if stopped() {
                return None;
            }
            order.sort_unstable();
            let mut seen = HashSet::new();
            let (mut next, mut from) = (Vec::new(), Vec::new());
            for (n, (_, i)) in order.into_iter().enumerate() {
                if n % 4096 == 4095 && stopped() {
                    return None;
                }
                let (parent, i) = (i as usize / N_MOVES, i as usize % N_MOVES);
                let y = put_before(i).cube().then(&level[parent]);
                if seen.insert(self.same(&y)) {
                    next.push(y);
                    from.push((parent as u32, i as u8));
                    if next.len() == width {
                        break;
                    }
                }
            }
            if next.is_empty() {
                return None;
            }
            level = next;
            levels.push(from);
        }
        None
    }

    /// The same for nodes that are as good as each other.
    fn same(&self, y: &Cube) -> u128 {
        match self.back.keys() {
            Some(keys) => keys.wanted_before(y).into(),
            None => {
                let y = y.bytes();
                let wanted = self.wanted.iter();
                wanted.fold(0, |k, &p| k | u128::from(y[p]) << (8 * p))
            }
        }
    }

    /// Scores the children of `nodes`, sequences of `g` moves: the lower the closer to the
    /// goal they seem.
    fn score(
        &self,
        nodes: &[Cube],
        g: usize,
        best: usize,
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> Scored {
        let mut out = Scored {
            scores: Vec::with_capacity(nodes.len() * N_MOVES),
            counts: vec![0; usize::from(HOPELESS) + 1],
            ends: Vec::new(),
        };
        let near = self.near_keys();
        for (n, y) in nodes.iter().enumerate() {
            if n % 4096 == 4095 && stopped() {
                break;
            }
            let at = y.bytes();
            let mut sums = [0u16; N_MOVES];
            let mut bounds = [0u8; N_MOVES];
            for b in &self.bounds {
                let [r0, r1, r2] = b.rows(&self.prepend, &at);
                for i in 0..N_MOVES {
                    let d = b.table[index(r0[i], r1[i], r2[i])];
                    sums[i] += u16::from(d);
                    bounds[i] = bounds[i].max(d);
                }
            }
            for i in 0..N_MOVES {
                let mut bound = bounds[i];
                match near {
                    Some((near, keys)) if bound <= near.radius => {
                        let d = near.get(self.child_key(keys, &at, i));
                        if let Some(d) = d.filter(|&d| g + usize::from(d) < best) {
                            out.ends.push((d, out.scores.len() + i));
                        }
                        bound = near.radius + 1;
                    }
                    None if bound == 0 => out.ends.push((0, out.scores.len() + i)),
                    _ => {}
                }
                if g + usize::from(bound) >= best {
                    sums[i] = HOPELESS;
                }
                out.counts[usize::from(sums[i])] += 1;
            }
            out.scores.extend(sums);
        }
        out
    }

    /// Completes a node with `d` moves before it, if it can be. `path` has its moves, last
    /// first.
    fn finish(&self, y: &Cube, d: u8, path: &mut Vec<Move>) -> Option<Vec<Move>> {
        if d == 0 {
            return self.solutions(y, path).into_iter().next();
        }
        let (near, keys) = self.near_keys()?;
        let at = y.bytes();
        for i in 0..N_MOVES {
            if near.get(self.child_key(keys, &at, i)) == Some(d - 1) {
                let m = put_before(i);
                path.push(m);
                if let Some(found) = self.finish(&m.cube().then(y), d - 1, path) {
                    return Some(found);
                }
                path.pop();
            }
        }
        None
    }
}

/// The children of some nodes of [`GoalSolver::improve`].
struct Scored {
    /// [`N_MOVES`] for each node.
    scores: Vec<u16>,
    /// How many have each score.
    counts: Vec<u32>,
    /// Those that seem to be near the start, by distance.
    ends: Vec<(u8, usize)>,
}
