//! The session: the puzzle as the user holds it, and how it got there.
//!
//! The puzzle is kept physically, as a [`Puzzle`]: any twist of any cell or layer,
//! and whole-puzzle rotations, change it directly.
//!
//! The caret ([`Session::cursor`]) sits after the twists in effect. Twisting the puzzle
//! goes on from there, in place of the twists after the caret: they were for a state that
//! isn't reached any more. Deletions edit the timeline like text, and keep what follows.
//! Edits (not caret moves) can be undone and redone.
//! Every change goes through these methods, so the history and the state never
//! disagree.

use hypersolve_core::Puzzle;
use hypersolve_core::{Notation, Twist};

/// The puzzle and its history, with undo and redo.
#[derive(Clone, Debug)]
pub struct Session {
    /// The state the history starts from, and what the timeline calls it.
    start: Puzzle,
    start_label: String,
    /// Every twist applied since the start; `history[..cursor]` are in effect, the
    /// rest can be redone.
    history: Vec<Twist>,
    cursor: usize,
    current: Puzzle,
    /// Twists applied to `current` since the view last took them, to animate.
    animation: Vec<Twist>,
    /// Whether moving along the timeline has turned the whole puzzle since the view last asked.
    turned: bool,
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
        Session::starting_at(Puzzle::SOLVED, "Solved")
    }
}

impl Session {
    /// The most twists an edit animates, rather than jumping to where it leads.
    const MOST_ANIMATED: usize = 10;

    /// An empty history starting at `start`.
    pub fn starting_at(start: Puzzle, label: impl Into<String>) -> Session {
        Session {
            start,
            start_label: label.into(),
            history: Vec::new(),
            cursor: 0,
            current: start,
            animation: Vec::new(),
            turned: false,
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

    /// Makes this the history and cursor. The puzzle goes back to where the histories part
    /// and on from there, animated if that takes at most `most` twists.
    fn go(&mut self, history: Vec<Twist>, cursor: usize, most: usize) {
        let both = self.twists().iter().zip(&history[..cursor]);
        let same = both.take_while(|(a, b)| a == b).count();
        let back = self.twists()[same..].iter().rev().map(|t| t.inverse());
        let steps: Vec<Twist> = back.chain(history[same..cursor].iter().copied()).collect();
        self.turned |= steps.iter().any(|t| t.is_rotation());
        self.history = history;
        self.cursor = cursor;
        if steps.len() <= most {
            self.animate(steps);
        } else {
            self.recompute();
        }
    }

    /// Twists the puzzle, for the view to animate.
    fn animate(&mut self, twists: impl IntoIterator<Item = Twist>) {
        for t in twists {
            self.current.twist(t);
            self.animation.push(t);
        }
    }

    /// Changes the start (keeping the history), jumping to the new state.
    pub fn set_start(&mut self, start: Puzzle, label: &str) {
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
            self.go(twists.to_vec(), cursor, 0);
        }
    }

    /// The puzzle as held now.
    pub fn puzzle(&self) -> &Puzzle {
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

    /// Does `twists` from the caret on, in place of what followed, as one edit (undone
    /// together).
    pub fn push(&mut self, twists: &[Twist]) {
        if twists.is_empty() {
            return;
        }
        self.record();
        self.history.truncate(self.cursor);
        self.history.extend(twists);
        self.cursor = self.history.len();
        self.animate(twists.iter().copied());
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
        let back = old.iter().rev().map(|t| t.inverse());
        self.animate(back.chain(new.iter().copied()));
        self.edits
            .amend(|(twists, cursor)| *twists == self.history && *cursor == self.cursor);
    }

    /// Deletes the twist before the caret (undoing it on the puzzle), like
    /// Backspace; returns whether there was one.
    pub fn delete_before(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        self.delete_range(self.cursor - 1..self.cursor);
        true
    }

    /// Deletes the twist after the caret, like Delete; returns whether there was one.
    pub fn delete_after(&mut self) -> bool {
        if self.cursor == self.history.len() {
            return false;
        }
        self.delete_range(self.cursor..self.cursor + 1);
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
        let mut history = self.history.clone();
        history.drain(start..end);
        let gone = self.cursor.clamp(start, end) - start;
        self.go(history, self.cursor - gone, Self::MOST_ANIMATED);
    }

    /// Replaces the timeline with `twists` as an edit that can be undone, with the
    /// caret at the end.
    pub fn edit_to(&mut self, twists: &[Twist]) {
        if self.history != twists {
            self.record();
            self.go(twists.to_vec(), twists.len(), 0);
        }
    }

    pub fn can_undo(&self) -> bool {
        self.edits.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.edits.can_redo()
    }

    /// Undoes the last edit, going to where its caret was.
    pub fn undo(&mut self) {
        let now = (self.history.clone(), self.cursor);
        if let Some((history, cursor)) = self.edits.undo(now) {
            self.go(history, cursor, Self::MOST_ANIMATED);
        }
    }

    /// Redoes the last undone edit.
    pub fn redo(&mut self) {
        let now = (self.history.clone(), self.cursor);
        if let Some((history, cursor)) = self.edits.redo(now) {
            self.go(history, cursor, Self::MOST_ANIMATED);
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
            self.move_to(self.cursor - 1, 1);
        }
    }

    /// Moves the caret forward a twist, applying it.
    pub fn step_forward(&mut self) {
        if self.can_step_forward() {
            self.move_to(self.cursor + 1, 1);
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
        self.move_to(cursor.min(self.history.len()), 0);
    }

    fn move_to(&mut self, cursor: usize, most: usize) {
        self.go(self.history.clone(), cursor, most);
    }

    /// The twists applied since the last call, in order, for the view to animate.
    /// (A new session has none: the view jumps to it.)
    pub fn take_animation(&mut self) -> Vec<Twist> {
        std::mem::take(&mut self.animation)
    }

    /// Whether moving along the timeline has turned the whole puzzle since the last call.
    pub fn take_turned(&mut self) -> bool {
        std::mem::take(&mut self.turned)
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

    /// Every physical twist: 8 cells × 23 rotations × 2 layer choices.
    fn all_twists() -> Vec<Twist> {
        let cells = Face::ALL.into_iter().flat_map(Twist::all);
        cells.flat_map(|t| [t, t.whole()]).collect()
    }

    fn scrambled(n: usize) -> Session {
        let all = all_twists();
        let mut s = Session::default();
        for i in 0..n {
            s.push(&[all[(i * 37 + 11) % all.len()]]);
        }
        s
    }

    #[test]
    fn stepping_retraces_the_states() {
        let mut s = scrambled(30);
        let end = *s.puzzle();
        let mut states = vec![end];
        while s.can_step_back() {
            s.step_back();
            states.push(*s.puzzle());
        }
        assert_eq!(*s.puzzle(), Puzzle::SOLVED);
        while s.can_step_forward() {
            s.step_forward();
            states.pop();
            assert_eq!(s.puzzle(), states.last().unwrap());
        }
        assert_eq!(*s.puzzle(), end);
    }

    /// The state after the caret's twists, from scratch.
    fn expected(s: &Session) -> Puzzle {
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
        // A twist takes the place of what followed the caret, until it is undone.
        s.jump(2);
        s.push(&[all[5]]);
        assert_eq!((s.cursor(), s.timeline().len()), (3, 3));
        assert_eq!(
            (&s.timeline()[..2], s.timeline()[2]),
            (&before[..2], all[5])
        );
        assert_eq!(*s.puzzle(), expected(&s));
        s.undo();
        assert_eq!((s.timeline(), s.cursor()), (before.as_slice(), 2));
        // Backspace removes the twist before the caret, and Delete the one after.
        s.jump(3);
        assert!(s.delete_before());
        assert_eq!((s.timeline().len(), s.cursor()), (5, 2));
        assert_eq!(*s.puzzle(), expected(&s));
        s.undo();
        s.jump(2);
        assert!(s.delete_after());
        assert_eq!(s.timeline().len(), 5);
        assert_eq!(*s.puzzle(), expected(&s));
        // A range around the caret: the caret goes to where it began.
        s.jump(4);
        s.delete_range(1..3);
        assert_eq!((s.timeline().len(), s.cursor()), (3, 2));
        assert_eq!(*s.puzzle(), expected(&s));
        s.delete_range(0..1);
        assert_eq!(s.cursor(), 1);
        // Undo walks every edit back, carets included; redo replays them.
        let mut undone = 0;
        while s.can_undo() {
            s.undo();
            assert_eq!(*s.puzzle(), expected(&s));
            undone += 1;
        }
        assert_eq!(s.timeline(), Session::default().timeline());
        assert_eq!(undone, 6 + 3);
        s.redo();
        s.redo();
        assert_eq!(s.timeline(), &before[..2]);
        // A new edit drops what could be redone.
        s.push(&[all[1]]);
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
        let end = *s.puzzle();
        s.jump(5);
        assert_eq!((s.cursor(), s.timeline().len()), (5, 12));
        let mut five = Session::default();
        five.push(&s.timeline()[..5]);
        assert_eq!(s.puzzle(), five.puzzle());
        s.jump(0);
        assert_eq!(*s.puzzle(), Puzzle::SOLVED);
        s.jump(99);
        assert_eq!((s.cursor(), *s.puzzle()), (12, end));
    }

    #[test]
    fn jumps_land_without_animating() {
        let mut s = scrambled(10);
        s.take_animation();
        s.jump(3);
        assert!(s.take_animation().is_empty());
        let mut three = Session::default();
        three.push(&s.timeline()[..3]);
        assert_eq!(s.puzzle(), three.puzzle());
    }

    #[test]
    fn small_edits_animate_when_undone() {
        let all = all_twists();
        let (turn, twist) = (all[1], all[2]);
        assert!(turn.is_rotation() && !twist.is_rotation());
        let mut s = scrambled(12);
        s.jump(5);
        s.take_turned();
        s.push(&[turn, twist]);
        s.take_animation();
        assert!(!s.take_turned());
        s.undo();
        assert_eq!(s.take_animation(), [twist.inverse(), turn.inverse()]);
        assert!(s.take_turned());
        assert_eq!((*s.puzzle(), s.timeline().len()), (expected(&s), 12));
        s.redo();
        assert_eq!(s.take_animation(), [turn, twist]);
        // The caret first goes to where the edit was made, and a long way at once.
        s.undo();
        s.jump(6);
        s.delete_after();
        s.jump(8);
        s.take_animation();
        s.undo();
        assert_eq!((s.cursor(), s.take_animation().len()), (6, 2));
        let mut s = scrambled(12);
        let every = s.timeline().to_vec();
        s.edit_to(&[]);
        s.take_animation();
        s.undo();
        assert!(s.take_animation().is_empty());
        assert_eq!(s.timeline(), every);
        assert_eq!(*s.puzzle(), expected(&s));
    }

    #[test]
    fn views_follow_a_changing_start_and_timeline() {
        let a = scrambled(8);
        let mut s = Session::default();
        s.edit_to(a.timeline());
        assert_eq!(s.puzzle(), a.puzzle());
        // Scrubbing survives an unchanged timeline.
        s.jump(3);
        s.edit_to(a.timeline());
        assert_eq!(s.cursor(), 3);
        // A new start keeps the history and cursor.
        let start = *scrambled(5).puzzle();
        s.set_start(start, "Start");
        let mut expected = start;
        for &t in &a.timeline()[..3] {
            expected.twist(t);
        }
        assert_eq!((*s.puzzle(), s.start_label()), (expected, "Start"));
        assert!(s.take_animation().is_empty());
        s.set_history(a.timeline(), 99);
        assert_eq!(s.cursor(), 8);
    }
}
