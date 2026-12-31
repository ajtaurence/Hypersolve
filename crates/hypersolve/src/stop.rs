//! Stopping a search from another thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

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
}

/// What ends a search, shared by its threads.
pub(crate) struct Halt<'a> {
    /// Set to end it, whatever the reason.
    pub stop: AtomicBool,
    /// Whether it was ended from outside or by the deadline, before it was done.
    cut_short: AtomicBool,
    deadline: Option<Instant>,
    /// The caller's.
    handle: Option<&'a Stop>,
    /// That of a search this one is part of.
    outer: Option<&'a Halt<'a>>,
}

impl<'a> Halt<'a> {
    /// Ends after `limit`, when `handle` is stopped, and with `outer`.
    pub fn new(
        limit: Option<Duration>,
        handle: Option<&'a Stop>,
        outer: Option<&'a Halt<'a>>,
    ) -> Halt<'a> {
        Halt {
            stop: AtomicBool::new(false),
            cut_short: AtomicBool::new(false),
            deadline: limit.and_then(|d| Instant::now().checked_add(d)),
            handle,
            outer,
        }
    }

    /// For a part of this search that ends after `limit`, or with it.
    pub fn within(&'a self, limit: Option<Duration>) -> Halt<'a> {
        Halt::new(limit, None, Some(self))
    }

    /// Whether the search is over. Looks at the clock, so not for every node. What ends it for
    /// an outer one has then ended that too.
    pub fn check(&self) -> bool {
        if self.is_stopped() {
            return true;
        }
        let over = self.outer.is_some_and(Halt::check)
            || self.handle.is_some_and(Stop::is_stopped)
            || self.deadline.is_some_and(|d| Instant::now() >= d);
        if over {
            self.cut_short();
        }
        over
    }

    /// Whether it is known to be over: [`Halt::check`] without looking.
    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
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

    /// The time left, if there is a limit.
    pub fn left(&self) -> Option<Duration> {
        let left = |d: Instant| d.saturating_duration_since(Instant::now());
        let outer = self.outer.and_then(Halt::left);
        self.deadline.map(left).into_iter().chain(outer).min()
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
