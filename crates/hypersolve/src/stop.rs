//! Stopping a search from another thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// A handle that stops a running search: clone it into the options, start the
/// search, and call [`Stop::stop`] from anywhere. The search returns its best result
/// so far, as if it had run out of time.
///
/// Clones share one flag. A stopped handle stays stopped; use a new one for the next
/// search.
#[derive(Clone, Debug, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn new() -> Stop {
        Stop::default()
    }

    /// Asks every search using this handle to stop.
    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    pub(crate) fn flag(&self) -> &AtomicBool {
        &self.0
    }
}

/// What ends a search, shared by its threads.
pub(crate) struct Halt<'a> {
    /// Set to end it, whatever the reason.
    pub stop: AtomicBool,
    /// Whether it was ended from outside or by the deadline, before it was done.
    pub cut_short: AtomicBool,
    pub deadline: Option<Instant>,
    /// What ends it from outside: the caller, or another search.
    pub others: [Option<&'a AtomicBool>; 2],
}

impl<'a> Halt<'a> {
    pub fn new(deadline: Option<Instant>, others: [Option<&'a AtomicBool>; 2]) -> Halt<'a> {
        Halt {
            stop: AtomicBool::new(false),
            cut_short: AtomicBool::new(false),
            deadline,
            others,
        }
    }

    /// Whether the search is over. Looks at the clock, so not for every node.
    pub fn check(&self) -> bool {
        if self.stop.load(Ordering::Relaxed) {
            return true;
        }
        let others = self.others.iter().flatten();
        let over = self.deadline.is_some_and(|d| Instant::now() >= d)
            || others.into_iter().any(|x| x.load(Ordering::Relaxed));
        if over {
            self.cut_short();
        }
        over
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn cut_short(&self) {
        self.cut_short.store(true, Ordering::Relaxed);
        self.stop();
    }

    pub fn was_cut_short(&self) -> bool {
        self.cut_short.load(Ordering::Relaxed)
    }
}

/// Stops the other threads of a search when the one holding it panics, which would
/// otherwise go unnoticed until they are done.
pub(crate) struct StopOnPanic<'a>(pub &'a AtomicBool);

impl Drop for StopOnPanic<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.store(true, Ordering::SeqCst);
        }
    }
}
