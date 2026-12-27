//! Tools for sequences of twists.

use hypersolve_core::moves::{rotation_twists, simplify, to_moves};
use hypersolve_core::oracle::Oracle;
use hypersolve_core::{SignedPerm, Twist};

/// The twists that undo `twists`.
pub fn invert(twists: &[Twist]) -> Vec<Twist> {
    twists.iter().rev().map(Twist::inverse).collect()
}

/// `twists` reflected along an axis (0..4 for x, y, z, w).
pub fn mirror(twists: &[Twist], axis: usize) -> Vec<Twist> {
    let mut signs = [1; 4];
    signs[axis] = -1;
    let s = SignedPerm::diagonal(signs);
    twists.iter().map(|t| t.conjugated(s)).collect()
}

/// The same thing done with consecutive twists of a cell merged or canceled: twists of
/// I, R, U and F, then the rotation of the whole puzzle that is left, if any.
pub fn merge(twists: &[Twist]) -> Vec<Twist> {
    let (moves, frame) = to_moves(twists.iter().copied());
    let moves = simplify(&moves);
    moves
        .iter()
        .map(|m| m.twist())
        .chain(rotation_twists(frame))
        .collect()
}

/// Facts about a sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Analysis {
    /// Twists as written, rotations included.
    pub twists: usize,
    /// Of those, whole-puzzle rotations.
    pub rotations: usize,
    /// Length in the solver's moves (STM), after simplifying.
    pub moves: usize,
    /// The whole-puzzle rotation it leaves, in the display notation ("" for none).
    pub rotation: String,
    /// How many times it must be repeated to return a solved puzzle to solved (up to
    /// a whole-puzzle rotation); `None` past [`ORDER_LIMIT`].
    pub order: Option<u64>,
    /// Whether it leaves a solved puzzle solved (up to a rotation).
    pub solves: bool,
}

/// The largest order [`analyze`] looks for.
pub const ORDER_LIMIT: u64 = 1_000_000;

pub fn analyze(twists: &[Twist]) -> Analysis {
    let (moves, frame) = to_moves(twists.iter().copied());
    let mut once = Oracle::SOLVED;
    for &t in twists {
        once.twist(t);
    }
    Analysis {
        twists: twists.len(),
        rotations: twists.iter().filter(|t| t.is_rotation()).count(),
        moves: simplify(&moves).len(),
        rotation: hypersolve_core::notation::format_rotation(frame),
        order: order(&once),
        solves: once.is_solved(),
    }
}

/// The least `k ≥ 1` with `x^k` solved up to a rotation.
pub fn order(x: &Oracle) -> Option<u64> {
    let mut power = *x;
    for k in 1..=ORDER_LIMIT {
        if power.is_solved() {
            return Some(k);
        }
        power = power.then(x);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use hypersolve_core::notation::parse_sequence;

    const SEQ: &str = "RU LF2 {1-2}RU' OB IUF UF {2}RF DB2 BU";

    fn parse(text: &str) -> Vec<Twist> {
        parse_sequence(text).unwrap()
    }

    fn state(twists: &[Twist]) -> Oracle {
        let mut o = Oracle::SOLVED;
        for &t in twists {
            o.twist(t);
        }
        o
    }

    #[test]
    fn inverting_undoes() {
        let seq = parse(SEQ);
        assert_eq!(state(&[seq.clone(), invert(&seq)].concat()), Oracle::SOLVED);
    }

    #[test]
    fn merging_keeps_the_state() {
        assert_eq!(state(&merge(&parse(SEQ))), state(&parse(SEQ)));
        assert_eq!(merge(&parse("RU RU'")), []);
        assert_eq!(merge(&parse("RU RU")), parse("RU2"));
    }

    #[test]
    fn mirroring_reverses_turns() {
        // Through x, a twist of R becomes one of L; RU (clockwise about U) becomes
        // LU' (still about U, the other way).
        assert_eq!(mirror(&parse("RU"), 0), parse("LU'"));
        let seq = parse("RU UR RU' UR' IF");
        for axis in 0..4 {
            let mirrored = mirror(&seq, axis);
            assert_eq!(mirror(&mirrored, axis), seq);
            assert_eq!(analyze(&mirrored).order, analyze(&seq).order);
        }
    }

    #[test]
    fn orders_are_right() {
        let order = |s: &str| analyze(&parse_sequence(s).unwrap()).order;
        assert_eq!(order(""), Some(1));
        assert_eq!(order("RU"), Some(4));
        assert_eq!(order("RU2"), Some(2));
        assert_eq!(order("RUF"), Some(2));
        assert_eq!(order("RUFO"), Some(3));
        // A rotation alone leaves the puzzle solved.
        assert_eq!(order("{1-2}RU"), Some(1));
        // A known order, computed by repeating the twists.
        let seq = parse_sequence(SEQ).unwrap();
        let k = order(SEQ).unwrap();
        let mut o = Oracle::SOLVED;
        for i in 1..=k {
            for &t in &seq {
                o.twist(t);
            }
            assert_eq!(o.is_solved(), i == k, "{i}");
        }
    }

    #[test]
    fn analysis_counts() {
        let a = analyze(&parse_sequence("RU RU {1-2}RU IF").unwrap());
        assert_eq!((a.twists, a.rotations, a.moves), (4, 1, 2));
        assert!(!a.rotation.is_empty() && !a.solves);
    }
}
