//! Sharing work between threads.

use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The parts of the work that one thread gets: whichever is next when it asks.
#[derive(Clone, Copy, Debug)]
pub struct Chunks<'a> {
    next: &'a AtomicUsize,
    n: usize,
    size: usize,
}

impl Iterator for Chunks<'_> {
    type Item = Range<usize>;

    #[inline]
    fn next(&mut self) -> Option<Range<usize>> {
        let start = self.next.fetch_add(self.size, Ordering::Relaxed);
        (start < self.n).then(|| start..(start + self.size).min(self.n))
    }
}

/// More threads than this are of no use.
pub const MOST_THREADS: usize = 1024;

/// Runs `work` on up to `threads` threads (at least one), which share out `0..n` in chunks
/// of `size`. Returns what each thread gives.
pub fn share<T: Send>(
    n: usize,
    size: usize,
    threads: usize,
    work: impl Fn(Chunks<'_>) -> T + Sync,
) -> Vec<T> {
    let next = &AtomicUsize::new(0);
    let threads = threads.min(MOST_THREADS).min(n.div_ceil(size)).max(1);
    std::thread::scope(|s| {
        let work = &work;
        let handles: Vec<_> = (0..threads)
            .map(|_| s.spawn(move || work(Chunks { next, n, size })))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("a worker panicked"))
            .collect()
    })
}

/// [`share`] with a size of chunk that keeps every thread busy to the end.
pub(crate) fn share_evenly<T: Send>(
    n: usize,
    threads: usize,
    work: impl Fn(Chunks<'_>) -> T + Sync,
) -> Vec<T> {
    let size = n.div_ceil(threads.clamp(1, MOST_THREADS) * 64).max(256);
    share(n, size, threads, work)
}
