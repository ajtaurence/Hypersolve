//! The session: the puzzle as the user holds it, and how it got there.
//!
//! The puzzle is kept physically, as an [`Oracle`]: any twist of any cell or layer,
//! and whole-puzzle rotations, change it directly.
//!
//! The timeline edits like text: the caret ([`Session::cursor`]) sits after the
//! twists in effect, new twists go in at the caret, and deletions remove twists
//! before or after it. Edits (not caret moves) can be undone and redone.
//! Every change goes through these methods, so the history and the state never
//! disagree.

use hypersolve_core::oracle::Oracle;
use hypersolve_core::{Notation, Twist};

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
    /// Of the timeline, with its caret.
    edits: Edits<(Vec<Twist>, usize)>,
}

/// What something was before each edit, to undo, and after, to redo.
#[derive(Clone, Debug)]
pub struct Edits<T> {
    before: Vec<T>,
    after: Vec<T>,
}

impl<T> Default for Edits<T> {
    fn default() -> Self {
        Edits {
            before: Vec::new(),
            after: Vec::new(),
        }
    }
}

impl<T> Edits<T> {
    /// More than anyone goes back.
    const MOST: usize = 1000;

    /// Notes what it was before an edit.
    pub fn record(&mut self, before: T) {
        if self.before.len() == Self::MOST {
            self.before.remove(0);
        }
        self.before.push(before);
        self.after.clear();
    }

    /// Makes a change part of the last edit, which is gone if it is `back` to what it was.
    fn amend(&mut self, back: impl FnOnce(&T) -> bool) {
        self.after.clear();
        self.before.pop_if(|before| back(before));
    }

    pub fn can_undo(&self) -> bool {
        !self.before.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.after.is_empty()
    }

    /// Undoes the last edit, given what it is `now`.
    pub fn undo(&mut self, now: T) -> Option<T> {
        let before = self.before.pop()?;
        self.after.push(now);
        Some(before)
    }

    /// Redoes the last undone edit.
    pub fn redo(&mut self, now: T) -> Option<T> {
        let after = self.after.pop()?;
        self.before.push(now);
        Some(after)
    }
}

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
            edits: Edits::default(),
        }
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

    pub fn is_solved(&self) -> bool {
        self.current.is_solved()
    }

    /// The twists in effect since the start.
    pub fn twists(&self) -> &[Twist] {
        &self.history[..self.cursor]
    }

    /// Remembers the timeline before an edit, for undo.
    fn record(&mut self) {
        self.edits.record((self.history.clone(), self.cursor));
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
        self.edits
            .amend(|(twists, cursor)| *twists == self.history && *cursor == self.cursor);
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
        self.edits.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.edits.can_redo()
    }

    /// Undoes the last edit, jumping to where its caret was.
    pub fn undo(&mut self) {
        let now = (self.history.clone(), self.cursor);
        if let Some((history, cursor)) = self.edits.undo(now) {
            self.set_history(&history, cursor);
        }
    }

    /// Redoes the last undone edit.
    pub fn redo(&mut self) {
        let now = (self.history.clone(), self.cursor);
        if let Some((history, cursor)) = self.edits.redo(now) {
            self.set_history(&history, cursor);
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

    /// Moves along the timeline until `cursor` twists are in effect (0 is the start),
    /// without animating.
    pub fn jump(&mut self, cursor: usize) {
        self.cursor = cursor.min(self.history.len());
        self.recompute();
    }

    /// The twists applied since the last call, in order, for the view to animate.
    /// (A new session has none: the view jumps to it.)
    pub fn take_animation(&mut self) -> Vec<Twist> {
        std::mem::take(&mut self.animation)
    }
}

/// How many of `twists` count as moves, rather than rotating the whole puzzle.
pub fn count_twists(twists: &[Twist]) -> usize {
    twists.iter().filter(|t| !t.is_rotation()).count()
}

/// Twists in the one display notation.
pub fn format_twists(twists: &[Twist]) -> String {
    Notation::Standard.format_sequence(twists)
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
        let mut o = s.start;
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
        let edits = s.edits.before.len();
        s.jump(0);
        s.step_forward();
        assert_eq!(s.edits.before.len(), edits);
        // Replacing the whole timeline is an edit too.
        s.edit_to(&before);
        assert_eq!((s.timeline(), s.cursor()), (before.as_slice(), 6));
        s.undo();
        assert_eq!(s.timeline().len(), 3);
    }

    #[test]
    fn jumps_move_along_the_timeline() {
        let mut s = scrambled(12);
        let end = *s.oracle();
        s.jump(5);
        assert_eq!((s.cursor(), s.timeline().len()), (5, 12));
        let mut five = Session::default();
        five.push_all(s.timeline()[..5].to_vec());
        assert_eq!(s.oracle(), five.oracle());
        s.jump(0);
        assert_eq!(*s.oracle(), Oracle::SOLVED);
        s.jump(99);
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
        s.edit_to(a.timeline());
        assert_eq!(s.oracle(), a.oracle());
        // Scrubbing survives an unchanged timeline.
        s.jump(3);
        s.edit_to(a.timeline());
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
}
