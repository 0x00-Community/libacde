use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

pub(crate) fn stopping() -> Option<Arc<std::sync::atomic::AtomicBool>> {
    None
}

pub(crate) const FRAME_HEAP: usize = 24 << 20;
pub(crate) const WORKER_HEAP: usize = 16 << 20;
const SMALLEST_HEAP: usize = 8 << 20;
const ROOM_STEP: usize = 4 << 20;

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

pub(crate) fn ran_out_of(reason: &str) -> String {
    format!("the worker ran out of {reason}")
}

pub(crate) struct HeapShare {
    budget: Arc<AtomicUsize>,
    granted: AtomicUsize,
    taken: AtomicUsize,
    most: usize,
}

impl HeapShare {
    pub(crate) fn budget(mb: usize) -> Arc<AtomicUsize> {
        Arc::new(AtomicUsize::new(mb << 20))
    }

    pub(crate) fn seated(budget: &Arc<AtomicUsize>, floor: usize, mb: Option<usize>) -> HeapShare {
        let most = mb.map_or(usize::MAX, |mb| mb.saturating_mul(1 << 20));
        HeapShare { budget: budget.clone(), granted: AtomicUsize::new(floor.min(most)), taken: AtomicUsize::new(0), most }
    }

    pub(crate) fn bytes(&self) -> usize {
        self.granted.load(Ordering::Acquire)
    }

    pub(crate) fn grow(&self, current: usize) -> Option<usize> {
        let room = self.most.checked_sub(current).filter(|room| *room > 0)?;
        let want = (current / 2).max(SMALLEST_HEAP).min(room);
        let more = take(&self.budget, want, SMALLEST_HEAP.min(current / 4).max(1).min(want))?;
        self.taken.fetch_add(more, Ordering::AcqRel);
        self.granted.fetch_add(more, Ordering::AcqRel);
        Some(current + more)
    }

    pub(crate) fn room(&self, held: usize, want: usize) -> usize {
        if want <= held {
            let back = (held - want).min(self.taken.load(Ordering::Acquire));
            self.taken.fetch_sub(back, Ordering::AcqRel);
            self.budget.fetch_add(back, Ordering::AcqRel);
            return held - back;
        }
        let more = want - held;
        match take(&self.budget, more.next_multiple_of(ROOM_STEP), more) {
            Some(got) => {
                self.taken.fetch_add(got, Ordering::AcqRel);
                held + got
            }
            None => held,
        }
    }
}

impl Drop for HeapShare {
    fn drop(&mut self) {
        self.budget.fetch_add(self.taken.load(Ordering::Acquire), Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seat_brings_its_first_heap_and_only_growth_comes_from_the_budget() {
        let budget = HeapShare::budget(25);
        let a = HeapShare::seated(&budget, WORKER_HEAP, None);
        let b = HeapShare::seated(&budget, FRAME_HEAP, Some(20));
        assert_eq!(a.bytes(), 16 << 20);
        assert_eq!(b.bytes(), 20 << 20, "never more than the realm's own ceiling");
        assert_eq!(budget.load(Ordering::Acquire), 25 << 20, "starting takes nothing from the budget");
        assert_eq!(a.grow(16 << 20), Some(24 << 20));
        assert_eq!(budget.load(Ordering::Acquire), 17 << 20);
        drop(a);
        assert_eq!(budget.load(Ordering::Acquire), 25 << 20, "what a realm grew by comes back when it ends");
    }

    #[test]
    fn buffer_room_comes_from_the_budget_and_goes_back_to_it() {
        let budget = HeapShare::budget(64);
        let share = HeapShare::seated(&budget, WORKER_HEAP, Some(16));
        assert_eq!(share.room(0, 1), 4 << 20, "room is taken in steps of 4 MB");
        assert_eq!(share.room(4 << 20, 50 << 20), 52 << 20);
        assert_eq!(budget.load(Ordering::Acquire), 12 << 20);
        assert_eq!(share.room(52 << 20, 70 << 20), 52 << 20, "no more room than the budget holds");
        assert_eq!(share.bytes(), 16 << 20, "room is not the realm's own heap");
        assert_eq!(share.room(52 << 20, 10 << 20), 10 << 20);
        assert_eq!(budget.load(Ordering::Acquire), 54 << 20, "room given back is the budget's again");
        drop(share);
        assert_eq!(budget.load(Ordering::Acquire), 64 << 20, "what is held when the realm ends goes back");
    }

    #[test]
    fn a_growing_worker_takes_more_until_the_budget_is_gone() {
        let budget = HeapShare::budget(20);
        let share = HeapShare::seated(&budget, WORKER_HEAP, None);
        assert_eq!(share.grow(16 << 20), Some(24 << 20), "half of the heap, at least 8 MB");
        assert_eq!(share.grow(24 << 20), Some(36 << 20));
        assert_eq!(share.grow(36 << 20), None, "nothing is left");
        assert_eq!(share.bytes(), 36 << 20);
        drop(share);
        assert_eq!(budget.load(Ordering::Acquire), 20 << 20);
    }
}
