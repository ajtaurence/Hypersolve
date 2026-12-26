//! Sequence tools: pure functions on move sequences, in the one display notation.
#![allow(
    dead_code,
    reason = "the pipeline and scramble checks are for the Transform, Simplify and Scramble nodes"
)]

use hypersolve_core::moves::{rotation_twists, simplify, to_moves};
use hypersolve_core::notation::{ParseTwistError, parse_sequence};
use hypersolve_core::oracle::Oracle;
use hypersolve_core::{Move, Notation, SignedPerm, Twist};
use serde::{Deserialize, Serialize};

use crate::state::format_twists;

/// How the output is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Form {
    /// The twists as given (after mirroring and inverting).
    #[default]
    AsWritten,
    /// As the solver's moves (twists of the four cells away from the reference
    /// piece), then the rotation they leave.
    Canonical,
    /// Canonical, with twists of the same cell merged and canceled.
    Simplified,
}

/// The transforms applied to a sequence, in order: mirror, invert, rewrite, notation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pipeline {
    /// Reflect through the hyperplane normal to this axis (0..4 for X, Y, Z, W).
    pub mirror: Option<usize>,
    pub invert: bool,
    pub form: Form,
    /// For canonical and simplified forms: end with the whole-puzzle rotation, so the
    /// result does exactly the same thing; without it, it matches up to a rotation.
    pub keep_rotation: bool,
    pub mc4d: bool,
}

impl Default for Pipeline {
    fn default() -> Self {
        Pipeline {
            mirror: None,
            invert: false,
            form: Form::AsWritten,
            keep_rotation: true,
            mc4d: false,
        }
    }
}

impl Pipeline {
    /// The twists after mirroring, inverting and rewriting.
    pub fn twists(&self, input: &[Twist]) -> Vec<Twist> {
        let mut twists = input.to_vec();
        if let Some(axis) = self.mirror {
            let mut signs = [1; 4];
            signs[axis] = -1;
            let s = SignedPerm::diagonal(signs);
            twists = twists.iter().map(|t| t.conjugated(s)).collect();
        }
        if self.invert {
            twists = invert_twists(&twists);
        }
        if self.form != Form::AsWritten {
            let (mut moves, frame) = to_moves(twists);
            if self.form == Form::Simplified {
                moves = simplify(&moves);
            }
            twists = moves.iter().map(|m| m.twist()).collect();
            if self.keep_rotation {
                twists.extend(rotation_twists(frame));
            }
        }
        twists
    }

    pub fn run(&self, text: &str) -> Result<String, ParseTwistError> {
        let twists = self.twists(&parse_sequence(text)?);
        Ok(if self.mc4d {
            Notation::Mc4d.format_sequence(&twists)
        } else {
            format_twists(&twists)
        })
    }
}

fn invert_twists(twists: &[Twist]) -> Vec<Twist> {
    twists.iter().rev().map(Twist::inverse).collect()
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

/// Checks a scramble: whether `moves_text` reaches the state of `seed_text`.
pub fn verify_scramble(seed_text: &str, moves_text: &str) -> Result<bool, String> {
    let seed: hypersolve::scramble::Seed = seed_text.trim().parse().map_err(|e| format!("{e}"))?;
    let twists = parse_sequence(moves_text).map_err(|e| e.to_string())?;
    let (moves, _) = to_moves(twists);
    Ok(hypersolve::scramble::verify(&seed.0, &moves))
}

/// A scramble from its seed and moves, if they match.
pub fn checked_scramble(seed_text: &str, moves_text: &str) -> Option<hypersolve::Scramble> {
    let seed: hypersolve::scramble::Seed = seed_text.trim().parse().ok()?;
    let (moves, _) = to_moves(parse_sequence(moves_text).ok()?);
    let moves: Vec<Move> = moves;
    hypersolve::scramble::verify(&seed.0, &moves).then_some(hypersolve::Scramble { seed, moves })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(p: Pipeline) -> impl Fn(&str) -> Result<String, ParseTwistError> {
        move |t| p.run(t)
    }

    const INVERT: Pipeline = Pipeline {
        invert: true,
        ..PLAIN
    };
    const PLAIN: Pipeline = Pipeline {
        mirror: None,
        invert: false,
        form: Form::AsWritten,
        keep_rotation: true,
        mc4d: false,
    };
    const CANONICAL: Pipeline = Pipeline {
        form: Form::Canonical,
        ..PLAIN
    };
    const SIMPLIFIED: Pipeline = Pipeline {
        form: Form::Simplified,
        ..PLAIN
    };
    const MC4D: Pipeline = Pipeline {
        mc4d: true,
        ..PLAIN
    };

    fn state(text: &str) -> Oracle {
        let mut o = Oracle::SOLVED;
        for t in parse_sequence(text).unwrap() {
            o.twist(t);
        }
        o
    }

    /// Equal up to a whole-puzzle rotation.
    fn same(a: &Oracle, b: &Oracle) -> bool {
        a.to_cube() == b.to_cube()
    }

    const SEQ: &str = "RU LF2 {1-2}RU' OB IUF UF {2}RF DB2 BU";

    #[test]
    fn tools_keep_or_undo_the_state() {
        let (invert, to_mc4d) = (run(INVERT), run(MC4D));
        let inv = invert(SEQ).unwrap();
        assert_eq!(state(&format!("{SEQ} {inv}")), Oracle::SOLVED);
        for p in [CANONICAL, SIMPLIFIED] {
            assert_eq!(state(&p.run(SEQ).unwrap()), state(SEQ));
        }
        // MC4D writes half turns as two quarter turns, so compare states, not text.
        assert_eq!(state(&to_mc4d(SEQ).unwrap()), state(SEQ));
    }

    #[test]
    fn simplify_merges_and_cancels() {
        let (simplify_text, invert) = (run(SIMPLIFIED), run(INVERT));
        assert_eq!(simplify_text("RU RU'").unwrap(), "");
        assert_eq!(simplify_text("RU RU").unwrap(), "RU2");
        assert!(invert("RU xyz").is_err());
    }

    #[test]
    fn every_pipeline_does_what_it_says() {
        let input = state(SEQ);
        let inverse = state(&INVERT.run(SEQ).unwrap());
        for mirror in [None, Some(0), Some(1), Some(2), Some(3)] {
            for invert in [false, true] {
                for form in [Form::AsWritten, Form::Canonical, Form::Simplified] {
                    for keep_rotation in [false, true] {
                        for mc4d in [false, true] {
                            let p = Pipeline {
                                mirror,
                                invert,
                                form,
                                keep_rotation,
                                mc4d,
                            };
                            let out = state(&p.run(SEQ).unwrap());
                            let expected = match (mirror, invert) {
                                (None, false) => input,
                                (None, true) => inverse,
                                (Some(_), _) => {
                                    // Mirroring twice gives back the input.
                                    let once = Pipeline {
                                        mirror,
                                        invert,
                                        ..Pipeline::default()
                                    };
                                    let back = Pipeline {
                                        mirror,
                                        invert,
                                        ..Pipeline::default()
                                    };
                                    let text = back.run(&once.run(SEQ).unwrap()).unwrap();
                                    assert_eq!(state(&text), input, "{p:?}");
                                    continue;
                                }
                            };
                            if keep_rotation || form == Form::AsWritten {
                                assert_eq!(out, expected, "{p:?}");
                            } else {
                                assert!(same(&out, &expected), "{p:?}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn mirroring_reverses_turns() {
        // Through x, a twist of R becomes one of L; RU (clockwise about U) becomes
        // LU' (still about U, the other way).
        let p = Pipeline {
            mirror: Some(0),
            ..Pipeline::default()
        };
        assert_eq!(
            p.run("RU").unwrap(),
            format_twists(&parse_sequence("LU'").unwrap())
        );
        // A mirrored sequence reaches the mirror image of the state: as many pieces
        // move, and a sequence that solves still solves.
        let commutator = "RU UR RU' UR'";
        let mirrored = p.run(commutator).unwrap();
        assert_eq!(
            analyze(&parse_sequence(&mirrored).unwrap()).order,
            analyze(&parse_sequence(commutator).unwrap()).order
        );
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

    #[test]
    fn scrambles_verify() {
        let line = include_str!("../../hypersolve/tests/fixtures/scrambles.txt")
            .lines()
            .find(|l| !l.starts_with('#') && !l.trim().is_empty())
            .unwrap();
        let mut parts = line.split_whitespace();
        let seed = parts.next().unwrap();
        let _index = parts.next().unwrap();
        let moves: Vec<&str> = parts.collect();
        let moves = moves.join(" ");
        assert_eq!(verify_scramble(seed, &moves), Ok(true));
        assert!(checked_scramble(seed, &moves).is_some());
        assert_eq!(verify_scramble(seed, &format!("{moves} RU")), Ok(false));
        assert!(verify_scramble("zz", &moves).is_err());
    }
}
