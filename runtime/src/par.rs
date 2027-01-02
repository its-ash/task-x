//! Ordered parallel map over a slice, on scoped threads.

use std::sync::atomic::{AtomicUsize, Ordering};

const MAX_THREADS: usize = 8;
const BLOCK: usize = 16;
const MIN_ITEMS: usize = 64;

pub fn threads() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::thread::available_parallelism().map_or(1, usize::from).min(MAX_THREADS))
}

/// `f` of every item, in the order of `items`. Short lists run on the calling thread.
pub fn map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let n = threads().min(items.len().div_ceil(BLOCK));
    if n < 2 || items.len() < MIN_ITEMS {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let work = || {
        let mut out: Vec<(usize, Vec<R>)> = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed) * BLOCK;
            if at >= items.len() {
                return out;
            }
            out.push((at, items[at..(at + BLOCK).min(items.len())].iter().map(&f).collect()));
        }
    };
    let mut blocks = std::thread::scope(|s| {
        let others: Vec<_> = (1..n).map(|_| s.spawn(work)).collect();
        let mut all = work();
        for h in others {
            all.extend(h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)));
        }
        all
    });
    blocks.sort_unstable_by_key(|(at, _)| *at);
    blocks.into_iter().flat_map(|(_, r)| r).collect()
}
