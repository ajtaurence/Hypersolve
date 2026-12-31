//! The tables made for a goal.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};

use hypersolve_core::a4::MUL;
use hypersolve_core::goal::{BYTES, Backward, Keys};
use hypersolve_core::{Cube, Move, N_MOVES};

/// Tables over three positions. More cut fewer nodes than they cost.
const BOUNDS: usize = 8;

/// Layers of a [`Bound`] larger than this aren't expanded: what is left is one move farther
/// at least.
const LARGEST_LAYER: usize = 400_000;

/// The most states looked at to extend [`Near`] by a layer.
/// Tests use a small table, to be quick and to search beyond it.
const LARGEST_NEAR: usize = if cfg!(test) { 40_000 } else { 40_000_000 };

/// What each move, put before a sequence, does to each byte of the state it leads to.
/// By the index of the move's inverse, since that is how sequences are filtered.
pub(super) type Prepend = Box<[[u8; N_MOVES]; BYTES]>;

pub(super) fn prepend() -> Prepend {
    let mut t = Box::new([[0; N_MOVES]; BYTES]);
    for (b, row) in t.iter_mut().enumerate() {
        for (x, m) in row.iter_mut().zip(Move::all()) {
            let c = m.inverse().cube();
            let p = b as u8 & 15;
            *x = c.piece_at(p) | MUL[b >> 4][usize::from(c.orientation_at(p).index())] << 4;
        }
    }
    t
}

/// The move put before a sequence by index `i` of [`Prepend`].
#[inline(always)]
pub(super) fn put_before(i: usize) -> Move {
    Move::new(i as u8).expect("an index of a move").inverse()
}

/// The set bits of a mask.
pub(super) fn bits(mut mask: u128) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        (mask != 0).then(|| {
            let i = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            i
        })
    })
}

/// The fewest moves until three positions look right, whatever the others do.
pub(super) struct Bound {
    pub(super) at: [usize; 3],
    pub(super) table: Vec<u8>,
}

#[inline(always)]
pub(super) fn index(a: u8, b: u8, c: u8) -> usize {
    (usize::from(a) * BYTES + usize::from(b)) * BYTES + usize::from(c)
}

impl Bound {
    /// `None` if they can't.
    pub(super) fn new(goal: &Backward, at: [usize; 3], prepend: &Prepend) -> Option<Bound> {
        const UNSEEN: u8 = u8::MAX;
        let mut table = vec![UNSEEN; BYTES.pow(3)];
        // Moves leave the piece at the last position alone.
        let bytes = || (0..BYTES as u8).filter(|b| b & 15 != 15);
        let other = |a: u8, b: u8| (a ^ b) & 15 != 0;
        let both = |a: &[u64; 3], b: &[u64; 3]| [a[0] & b[0], a[1] & b[1], a[2] & b[2]];
        let mut frontier = Vec::new();
        for a in bytes() {
            for b in bytes().filter(|&b| other(a, b)) {
                let ab = both(goal.matches(at[0], a), goal.matches(at[1], b));
                if ab == [0; 3] {
                    continue;
                }
                for c in bytes().filter(|&c| other(a, c) && other(b, c)) {
                    if both(&ab, goal.matches(at[2], c)) != [0; 3] {
                        table[index(a, b, c)] = 0;
                        frontier.push([a, b, c]);
                    }
                }
            }
        }
        if frontier.is_empty() {
            return None;
        }
        let mut d = 0;
        while !frontier.is_empty() && frontier.len() <= LARGEST_LAYER {
            d += 1;
            let mut next = Vec::new();
            for x in frontier {
                let [a, b, c] = x.map(|b| &prepend[usize::from(b)]);
                for ((&a, &b), &c) in a.iter().zip(b).zip(c) {
                    let slot = &mut table[index(a, b, c)];
                    if *slot == UNSEEN {
                        *slot = d;
                        next.push([a, b, c]);
                    }
                }
            }
            frontier = next;
        }
        for x in &mut table {
            *x = (*x).min(d + 1);
        }
        Some(Bound { at, table })
    }

    /// Its three rows of `prepend` for the children of `y`.
    #[inline(always)]
    pub(super) fn rows<'a>(&self, prepend: &'a Prepend, y: &[u8; 16]) -> [&'a [u8; N_MOVES]; 3] {
        self.at.map(|p| &prepend[usize::from(y[p])])
    }
}

/// Up to [`BOUNDS`] triples of the positions something is wanted at (and others, if those
/// are too few), using them evenly and sharing few pairs.
pub(super) fn triples(wanted: &[usize]) -> Vec<[usize; 3]> {
    let mut spots = wanted.to_vec();
    let others = (0..15).filter(|p| !wanted.contains(p));
    spots.extend(others.take(3usize.saturating_sub(wanted.len())));
    let mut all = Vec::new();
    for (i, &a) in spots.iter().enumerate() {
        for (j, &b) in spots.iter().enumerate().skip(i + 1) {
            all.extend(spots[j + 1..].iter().map(|&c| [a, b, c]));
        }
    }
    let mut out: Vec<[usize; 3]> = Vec::new();
    while out.len() < BOUNDS && !all.is_empty() {
        let shared = |x: &[usize; 3], t: &[usize; 3]| t.iter().filter(|p| x.contains(p)).count();
        let cost = |x: &[usize; 3]| {
            let shared: Vec<usize> = out.iter().map(|t| shared(x, t)).collect();
            (
                shared.iter().sum::<usize>(),
                shared.iter().filter(|&&n| n >= 2).count(),
            )
        };
        let best = (0..all.len())
            .min_by_key(|&i| cost(&all[i]))
            .expect("some are left");
        out.push(all.swap_remove(best));
    }
    out
}

/// The distances from the start of the states near it, by their keys ([`Keys`]).
pub(super) struct Near {
    /// Part of a key and the distance plus one, or 0. A state can seem to be here that
    /// isn't, but one that is here is found.
    slots: Vec<AtomicU32>,
    pub(super) radius: u8,
}

impl Near {
    pub(super) fn new(starts: &[Cube], keys: &Keys, threads: usize) -> Near {
        // By whole keys while layers are small, since a state missed would hide those
        // behind it.
        let mut seen = HashSet::new();
        let mut layers: Vec<Vec<(u128, Cube)>> = Vec::new();
        let mut frontier = Vec::new();
        for &x in starts {
            let key = keys.of_state(&x);
            if seen.insert(key) {
                frontier.push((key, x));
            }
        }
        while frontier.len() * N_MOVES <= LARGEST_NEAR / 32 && !frontier.is_empty() {
            let mut next = Vec::new();
            for (_, x) in &frontier {
                for m in Move::cubes() {
                    let x = x.then(m);
                    let key = keys.of_state(&x);
                    if seen.insert(key) {
                        next.push((key, x));
                    }
                }
            }
            layers.push(std::mem::replace(&mut frontier, next));
        }
        // The last layer only goes into the table. At least a quarter of its moves follow one
        // of the same cell and lead nowhere new, if there was a move before.
        let last = frontier.len() * N_MOVES;
        let expand = last <= LARGEST_NEAR;
        let new = if layers.is_empty() {
            last
        } else {
            last / 4 * 3
        };
        let states = seen.len() + if expand { new } else { 0 };
        let size = (states / 4 * 5).max(16).next_power_of_two();
        layers.push(frontier);
        let near = Near {
            slots: (0..size).map(|_| AtomicU32::new(0)).collect(),
            radius: (layers.len() - 1) as u8 + u8::from(expand),
        };
        for (d, layer) in layers.iter().enumerate() {
            for (key, _) in layer {
                near.insert(*key as u64, d as u8);
            }
        }
        debug_assert!(near.radius < 15, "distances have four bits");
        let frontier = &layers[layers.len() - 1];
        if expand && !frontier.is_empty() {
            let near = &near;
            std::thread::scope(|s| {
                for part in frontier.chunks(frontier.len().div_ceil(threads)) {
                    s.spawn(move || {
                        for (_, x) in part {
                            for m in Move::cubes() {
                                near.insert(keys.of_state(&x.then(m)) as u64, near.radius);
                            }
                        }
                    });
                }
            });
        }
        near
    }

    #[inline(always)]
    fn slot(&self, key: u64) -> usize {
        (key >> 32) as usize & (self.slots.len() - 1)
    }

    /// Adds a state unless it is there. States must come in order of distance.
    fn insert(&self, key: u64, distance: u8) {
        let tag = (key as u32) << 4;
        let mut i = self.slot(key);
        loop {
            let mut x = self.slots[i].load(Ordering::Relaxed);
            if x == 0 {
                let new = tag | u32::from(distance + 1);
                match self.slots[i].compare_exchange(0, new, Ordering::Relaxed, Ordering::Relaxed) {
                    Ok(_) => return,
                    Err(other) => x = other,
                }
            }
            if x & !15 == tag {
                return;
            }
            i = (i + 1) & (self.slots.len() - 1);
        }
    }

    /// The distance of a state, if it is within the radius.
    #[inline(always)]
    pub(super) fn get(&self, key: u64) -> Option<u8> {
        let tag = (key as u32) << 4;
        let mut i = self.slot(key);
        loop {
            let x = self.slots[i].load(Ordering::Relaxed);
            if x == 0 {
                return None;
            }
            if x & !15 == tag {
                return Some((x & 15) as u8 - 1);
            }
            i = (i + 1) & (self.slots.len() - 1);
        }
    }
}
