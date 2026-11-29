use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(feature = "engine-v8")]
mod v8;
#[cfg(feature = "engine-v8")]
pub use self::v8::*;

#[cfg(not(feature = "engine-v8"))]
pub(crate) fn stopping() -> Option<Arc<std::sync::atomic::AtomicBool>> {
    None
}

pub const MAX_LIVE: usize = 64;
const FIRST_HEAP: usize = 16 << 20;
const SMALLEST_HEAP: usize = 8 << 20;

fn take(budget: &AtomicUsize, want: usize, least: usize) -> Option<usize> {
    let mut got = 0;
    budget
        .try_update(Ordering::AcqRel, Ordering::Acquire, |left| {
            got = want.min(left);
            (got >= least).then(|| left - got)
        })
        .ok()?;
    Some(got)
}

pub(crate) const NO_HEAP_LEFT: &str = "the page's workers already use all of its memory";

pub(crate) fn ran_out_of(reason: &str) -> String {
    format!("the worker ran out of {reason}")
}

pub(crate) struct HeapShare {
    budget: Arc<AtomicUsize>,
    granted: AtomicUsize,
}

impl HeapShare {
    pub(crate) fn budget(mb: usize) -> Arc<AtomicUsize> {
        Arc::new(AtomicUsize::new(mb << 20))
    }

    pub(crate) fn reserve(budget: &Arc<AtomicUsize>) -> Option<HeapShare> {
        let first = take(budget, FIRST_HEAP, SMALLEST_HEAP)?;
        Some(HeapShare { budget: budget.clone(), granted: AtomicUsize::new(first) })
    }

    pub(crate) fn bytes(&self) -> usize {
        self.granted.load(Ordering::Acquire)
    }

    pub(crate) fn grow(&self, current: usize) -> Option<usize> {
        let more = take(&self.budget, (current / 2).max(SMALLEST_HEAP), SMALLEST_HEAP.min(current / 4).max(1))?;
        self.granted.fetch_add(more, Ordering::AcqRel);
        Some(current + more)
    }
}

impl Drop for HeapShare {
    fn drop(&mut self) {
        self.budget.fetch_add(self.granted.load(Ordering::Acquire), Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workers_share_the_page_heap_budget() {
        let budget = HeapShare::budget(25);
        let a = HeapShare::reserve(&budget).unwrap();
        assert_eq!(a.bytes(), 16 << 20);
        let b = HeapShare::reserve(&budget).unwrap();
        assert_eq!(b.bytes(), 9 << 20, "the second gets what is left");
        assert!(HeapShare::reserve(&budget).is_none(), "nothing left for a third");
        assert_eq!(take(&budget, 1, 1), None);
        drop(a);
        assert_eq!(budget.load(Ordering::Acquire), 16 << 20, "a worker's heap comes back when it ends");
        drop(b);
        assert_eq!(budget.load(Ordering::Acquire), 25 << 20);
    }

    #[test]
    fn a_growing_worker_takes_more_until_the_budget_is_gone() {
        let budget = HeapShare::budget(40);
        let share = HeapShare::reserve(&budget).unwrap();
        assert_eq!(share.grow(16 << 20), Some(24 << 20), "half of the heap, at least 8 MB");
        assert_eq!(share.grow(24 << 20), Some(36 << 20));
        assert_eq!(share.grow(36 << 20), None, "4 MB left is less than the 8 MB it would need");
        assert_eq!(share.bytes(), 36 << 20);
        drop(share);
        assert_eq!(budget.load(Ordering::Acquire), 40 << 20);
    }
}
