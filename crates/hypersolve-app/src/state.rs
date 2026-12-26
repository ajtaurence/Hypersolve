//! The session: the puzzle as the user holds it, and how it got there.
//!
//! The puzzle is kept physically, as an [`Oracle`]: any twist of any cell or layer,
//! and whole-puzzle rotations, change it directly. The solvers work on the normalized
//! [`Cube`] (the reference piece at home), so the session also gives that, and turns
//! a solver's moves back into physical twists through the current frame.
//!
//! The timeline edits like text: the caret ([`Session::cursor`]) sits after the
//! twists in effect, new twists go in at the caret, and deletions remove twists
//! before or after it. Edits (not caret moves) can be undone and redone.
//! Every change goes through these methods, so the history and the state never
//! disagree.
#![allow(
    dead_code,
    reason = "scramble and solver hooks are for the solve panel"
)]

use hypersolve::Scramble;
use hypersolve_core::notation::{ParseTwistError, parse_sequence};
use hypersolve_core::oracle::Oracle;
use hypersolve_core::{Cube, Move, Notation, SignedPerm, Twist};

/// The puzzle and its history, with undo and redo.
#[derive(Clone, Debug)]
pub struct Session {
    /// The state the history starts from, and what the timeline calls it.
    start: Oracle,
    start_label: String,
    /// Every twist applied since the start; `history[..cursor]` are in effect, the
    /// rest can be redone.
    history: Vec<Twist>,
    cursor: usize,
    current: Oracle,
    /// Twists applied to `current` since the view last took them, to animate.
    animation: Vec<Twist>,
    /// Timelines (with their carets) before each edit, to undo; and after, to redo.
    undo: Vec<(Vec<Twist>, usize)>,
    redo: Vec<(Vec<Twist>, usize)>,
}

/// How many edits can be undone.
const UNDO_LIMIT: usize = 1000;

impl Default for Session {
    fn default() -> Self {
        Session::starting_at(Oracle::SOLVED, "Solved")
    }
}

impl Session {
    /// An empty history starting at `start`.
    pub fn starting_at(start: Oracle, label: impl Into<String>) -> Session {
        Session {
            start,
            start_label: label.into(),
            history: Vec::new(),
            cursor: 0,
            current: start,
            animation: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    /// A session starting from a scramble's state.
    pub fn from_scramble(scramble: Scramble) -> Session {
        let mut start = Oracle::SOLVED;
        for m in &scramble.moves {
            start.twist(m.twist());
        }
        Session::starting_at(start, format!("Scramble {}", scramble.seed))
    }

    pub fn start(&self) -> &Oracle {
        &self.start
    }

    pub fn start_label(&self) -> &str {
        &self.start_label
    }

    /// Recomputes the current state from the start, without animating.
    fn recompute(&mut self) {
        self.current = self.start;
        for &t in &self.history[..self.cursor] {
            self.current.twist(t);
        }
        self.animation.clear();
    }

    /// Changes the start (keeping the history), jumping to the new state.
    pub fn set_start(&mut self, start: Oracle, label: &str) {
        if label != self.start_label {
            self.start_label = label.to_owned();
        }
        if start != self.start {
            self.start = start;
            self.recompute();
        }
    }

    /// Replaces the history (if it differs) with `twists`, all in effect, jumping to
    /// the new state.
    pub fn set_timeline(&mut self, twists: &[Twist]) {
        if self.history != twists {
            self.history = twists.to_vec();
            self.cursor = twists.len();
            self.recompute();
        }
    }

    /// Replaces the history and cursor (if they differ), jumping to the new state.
    pub fn set_history(&mut self, twists: &[Twist], cursor: usize) {
        let cursor = cursor.min(twists.len());
        if self.history != twists || self.cursor != cursor {
            self.history = twists.to_vec();
            self.cursor = cursor;
            self.recompute();
        }
    }

    /// The puzzle as held now.
    pub fn oracle(&self) -> &Oracle {
        &self.current
    }

    /// The normalized state, for the solvers.
    pub fn cube(&self) -> Cube {
        self.current.to_cube()
    }

    /// The whole-puzzle rotation of the held puzzle relative to [`Session::cube`].
    pub fn frame(&self) -> SignedPerm {
        self.current.pieces[15]
    }

    pub fn is_solved(&self) -> bool {
        self.current.is_solved()
    }

    /// The twists in effect since the start.
    pub fn twists(&self) -> &[Twist] {
        &self.history[..self.cursor]
    }

    /// Remembers the timeline before an edit, for undo.
    fn record(&mut self) {
        if self.undo.len() == UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.undo.push((self.history.clone(), self.cursor));
        self.redo.clear();
    }

    /// Inserts a twist at the caret, applying it.
    pub fn push(&mut self, t: Twist) {
        self.record();
        self.history.insert(self.cursor, t);
        self.cursor += 1;
        self.current.twist(t);
        self.animation.push(t);
    }

    /// Inserts twists at the caret as one edit (undone together).
    pub fn push_all(&mut self, twists: impl IntoIterator<Item = Twist>) {
        let mut twists = twists.into_iter().peekable();
        if twists.peek().is_none() {
            return;
        }
        self.record();
        for t in twists {
            self.history.insert(self.cursor, t);
            self.cursor += 1;
            self.current.twist(t);
            self.animation.push(t);
        }
    }

    /// Applies solver moves (generators of the normalized state) to the held puzzle:
    /// each becomes the physical twist it is in the current frame.
    pub fn push_moves(&mut self, moves: &[Move]) {
        for m in moves {
            let t = m.twist().conjugated(self.frame());
            self.push(t);
        }
    }

    /// Replaces the `n` twists before the caret with `new`, amending the last edit
    /// rather than making another (so one undo still takes back the whole edit).
    /// Animates as undoing the old twists, then doing the new.
    pub fn amend_before_caret(&mut self, n: usize, new: &[Twist]) {
        let start = self.cursor - n;
        let old: Vec<Twist> = self
            .history
            .splice(start..self.cursor, new.iter().copied())
            .collect();
        self.cursor = start + new.len();
        for t in old
            .iter()
            .rev()
            .map(Twist::inverse)
            .chain(new.iter().copied())
        {
            self.current.twist(t);
            self.animation.push(t);
        }
        self.redo.clear();
    }

    /// Parses `text` (any accepted notation, mixed freely) and inserts it. Nothing
    /// is inserted if any twist fails to parse.
    pub fn push_text(&mut self, text: &str) -> Result<usize, ParseTwistError> {
        let twists = parse_sequence(text)?;
        let n = twists.len();
        self.push_all(twists);
        Ok(n)
    }

    /// Deletes the twist before the caret (undoing it on the puzzle), like
    /// Backspace; returns whether there was one.
    pub fn delete_before(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        self.record();
        self.cursor -= 1;
        let t = self.history.remove(self.cursor).inverse();
        self.current.twist(t);
        self.animation.push(t);
        true
    }

    /// Deletes the twist after the caret, like Delete; returns whether there was one.
    pub fn delete_after(&mut self) -> bool {
        if self.cursor == self.history.len() {
            return false;
        }
        self.record();
        self.history.remove(self.cursor);
        true
    }

    /// Deletes the twists in `range`, moving the caret with the twists around it.
    pub fn delete_range(&mut self, range: std::ops::Range<usize>) {
        let end = range.end.min(self.history.len());
        let start = range.start.min(end);
        if start == end {
            return;
        }
        self.record();
        self.history.drain(start..end);
        if self.cursor >= end {
            self.cursor -= end - start;
        } else if self.cursor > start {
            self.cursor = start;
        }
        self.recompute();
    }

    /// Replaces the timeline with `twists` as an edit that can be undone, with the
    /// caret at the end.
    pub fn edit_to(&mut self, twists: &[Twist]) {
        if self.history != twists {
            self.record();
            self.history = twists.to_vec();
            self.cursor = twists.len();
            self.recompute();
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Undoes the last edit, jumping to where its caret was.
    pub fn undo(&mut self) {
        if let Some((history, cursor)) = self.undo.pop() {
            let now = std::mem::replace(&mut self.history, history);
            self.redo.push((now, self.cursor));
            self.cursor = cursor;
            self.recompute();
        }
    }

    /// Redoes the last undone edit.
    pub fn redo(&mut self) {
        if let Some((history, cursor)) = self.redo.pop() {
            let now = std::mem::replace(&mut self.history, history);
            self.undo.push((now, self.cursor));
            self.cursor = cursor;
            self.recompute();
        }
    }

    pub fn can_step_back(&self) -> bool {
        self.cursor > 0
    }

    pub fn can_step_forward(&self) -> bool {
        self.cursor < self.history.len()
    }

    /// Moves the caret back a twist, undoing it on the puzzle.
    pub fn step_back(&mut self) {
        if self.can_step_back() {
            self.cursor -= 1;
            let t = self.history[self.cursor].inverse();
            self.current.twist(t);
            self.animation.push(t);
        }
    }

    /// Moves the caret forward a twist, applying it.
    pub fn step_forward(&mut self) {
        if self.can_step_forward() {
            let t = self.history[self.cursor];
            self.current.twist(t);
            self.animation.push(t);
            self.cursor += 1;
        }
    }

    /// Every twist in the timeline, including those that can be redone.
    pub fn timeline(&self) -> &[Twist] {
        &self.history
    }

    /// How many twists of the timeline are in effect.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Moves along the timeline until `cursor` twists are in effect (0 is the start).
    pub fn goto(&mut self, cursor: usize) {
        let cursor = cursor.min(self.history.len());
        while self.cursor > cursor {
            self.step_back();
        }
        while self.cursor < cursor {
            self.step_forward();
        }
    }

    /// [`Session::goto`] without animating: the view jumps straight there.
    pub fn jump(&mut self, cursor: usize) {
        self.goto(cursor);
        self.animation.clear();
    }

    /// The twists applied since the last call, in order, for the view to animate.
    /// (A new session has none: the view jumps to it.)
    pub fn take_animation(&mut self) -> Vec<Twist> {
        std::mem::take(&mut self.animation)
    }

    /// The twists since the start, in the display notation.
    pub fn twists_text(&self) -> String {
        format_twists(self.twists())
    }
}

/// Twists in the one display notation.
pub fn format_twists(twists: &[Twist]) -> String {
    Notation::Standard.format_sequence(twists)
}

/// Generators in the one display notation.
pub fn format_moves(moves: &[Move]) -> String {
    let twists: Vec<Twist> = moves.iter().map(|m| m.twist()).collect();
    format_twists(&twists)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hypersolve_core::Face;
    use hypersolve_core::twist::{Layer, cell_twists};

    /// Every physical twist: 8 cells × 23 rotations × 2 layer choices.
    fn all_twists() -> Vec<Twist> {
        let mut v = Vec::new();
        for f in Face::ALL {
            for &(rot, _) in cell_twists(f) {
                for layer in [Layer::This, Layer::Both] {
                    v.push(Twist::new(f, rot, layer).unwrap());
                }
            }
        }
        v
    }

    fn scrambled(n: usize) -> Session {
        let all = all_twists();
        let mut s = Session::default();
        for i in 0..n {
            s.push(all[(i * 37 + 11) % all.len()]);
        }
        s
    }

    #[test]
    fn stepping_retraces_the_states() {
        let mut s = scrambled(30);
        let end = *s.oracle();
        let mut states = vec![end];
        while s.can_step_back() {
            s.step_back();
            states.push(*s.oracle());
        }
        assert_eq!(*s.oracle(), Oracle::SOLVED);
        while s.can_step_forward() {
            s.step_forward();
            states.pop();
            assert_eq!(s.oracle(), states.last().unwrap());
        }
        assert_eq!(*s.oracle(), end);
    }

    /// The state after the caret's twists, from scratch.
    fn expected(s: &Session) -> Oracle {
        let mut o = *s.start();
        for &t in s.twists() {
            o.twist(t);
        }
        o
    }

    #[test]
    fn edits_work_like_text() {
        let all = all_twists();
        let mut s = scrambled(6);
        let before = s.timeline().to_vec();
        // A twist goes in at the caret, keeping what follows.
        s.jump(2);
        s.push(all[5]);
        assert_eq!(s.timeline().len(), 7);
        assert_eq!((s.cursor(), s.timeline()[2]), (3, all[5]));
        assert_eq!(&s.timeline()[3..], &before[2..]);
        assert_eq!(*s.oracle(), expected(&s));
        // Backspace removes it again; Delete removes the next one.
        assert!(s.delete_before());
        assert_eq!((s.timeline(), s.cursor()), (before.as_slice(), 2));
        assert_eq!(*s.oracle(), expected(&s));
        assert!(s.delete_after());
        assert_eq!(s.timeline().len(), 5);
        assert_eq!(*s.oracle(), expected(&s));
        // A range around the caret: the caret goes to where it began.
        s.jump(4);
        s.delete_range(1..3);
        assert_eq!((s.timeline().len(), s.cursor()), (3, 2));
        assert_eq!(*s.oracle(), expected(&s));
        s.delete_range(0..1);
        assert_eq!(s.cursor(), 1);
        // Undo walks every edit back, carets included; redo replays them.
        let mut undone = 0;
        while s.can_undo() {
            s.undo();
            assert_eq!(*s.oracle(), expected(&s));
            undone += 1;
        }
        assert_eq!(s.timeline(), Session::default().timeline());
        assert_eq!(undone, 6 + 5);
        s.redo();
        s.redo();
        assert_eq!(s.timeline(), &before[..2]);
        // A new edit drops what could be redone.
        s.push(all[1]);
        assert!(!s.can_redo());
        // Moving the caret is not an edit.
        let edits = s.undo.len();
        s.jump(0);
        s.step_forward();
        assert_eq!(s.undo.len(), edits);
        // Replacing the whole timeline is an edit too.
        s.edit_to(&before);
        assert_eq!((s.timeline(), s.cursor()), (before.as_slice(), 6));
        s.undo();
        assert_eq!(s.timeline().len(), 3);
    }

    #[test]
    fn solver_moves_apply_in_the_current_frame() {
        // Rotations and twists of cells next to the reference piece leave a frame.
        let mut s = scrambled(40);
        assert_ne!(s.frame(), SignedPerm::IDENTITY);
        let before = s.cube();
        let moves: Vec<Move> = Move::all().step_by(5).collect();
        s.push_moves(&moves);
        assert_eq!(s.cube(), before.apply_all(moves.iter().copied()));
    }

    #[test]
    fn a_solution_solves_the_held_puzzle() {
        let mut s = scrambled(25);
        // Solve by undoing, as generators: the inverse of the normalized state's
        // generator sequence.
        let (moves, _) = hypersolve_core::moves::to_moves(s.twists().to_vec());
        let solution: Vec<Move> = moves
            .iter()
            .rev()
            .map(|m| {
                let t = m.twist().inverse();
                Move::from_face_rotation(t.face(), t.rotation()).unwrap()
            })
            .collect();
        s.push_moves(&solution);
        assert!(s.is_solved());
    }

    #[test]
    fn scrambles_start_from_their_state() {
        let moves: Vec<Move> = Move::all().step_by(9).collect();
        let key = hypersolve::scramble::Seed(Box::new([1, 2, 3]));
        let s = Session::from_scramble(Scramble {
            seed: key,
            moves: moves.clone(),
        });
        assert_eq!(s.cube(), Cube::SOLVED.apply_all(moves));
        assert!(s.twists().is_empty() && !s.can_step_back());
    }

    #[test]
    fn goto_moves_along_the_timeline() {
        let mut s = scrambled(12);
        let end = *s.oracle();
        s.goto(5);
        assert_eq!((s.cursor(), s.timeline().len()), (5, 12));
        let mut five = Session::default();
        five.push_all(s.timeline()[..5].to_vec());
        assert_eq!(s.oracle(), five.oracle());
        s.goto(0);
        assert_eq!(*s.oracle(), Oracle::SOLVED);
        s.goto(99);
        assert_eq!((s.cursor(), *s.oracle()), (12, end));
    }

    #[test]
    fn jumps_land_without_animating() {
        let mut s = scrambled(10);
        s.take_animation();
        s.jump(3);
        assert!(s.take_animation().is_empty());
        let mut three = Session::default();
        three.push_all(s.timeline()[..3].to_vec());
        assert_eq!(s.oracle(), three.oracle());
    }

    #[test]
    fn views_follow_a_changing_start_and_timeline() {
        let a = scrambled(8);
        let mut s = Session::default();
        s.set_timeline(a.timeline());
        assert_eq!(s.oracle(), a.oracle());
        // Scrubbing survives an unchanged timeline.
        s.jump(3);
        s.set_timeline(a.timeline());
        assert_eq!(s.cursor(), 3);
        // A new start keeps the history and cursor.
        let start = *scrambled(5).oracle();
        s.set_start(start, "Start");
        let mut expected = start;
        for &t in &a.timeline()[..3] {
            expected.twist(t);
        }
        assert_eq!((*s.oracle(), s.start_label()), (expected, "Start"));
        assert!(s.take_animation().is_empty());
        s.set_history(a.timeline(), 99);
        assert_eq!(s.cursor(), 8);
    }

    #[test]
    fn text_is_all_or_nothing() {
        let mut s = Session::default();
        assert_eq!(s.push_text("RU UF2 {1-2}RU' IF"), Ok(4));
        let text = s.twists_text();
        assert!(s.push_text("RU xyz").is_err());
        assert_eq!(s.twists_text(), text);
        // The display form parses back to the same state.
        let mut t = Session::default();
        t.push_text(&text).unwrap();
        assert_eq!(t.oracle(), s.oracle());
    }
}
