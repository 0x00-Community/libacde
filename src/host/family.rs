use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError, Weak};

use crate::host::worker::HeapShare;

pub(crate) const SEATS: usize = 64;
const HEAPS_PER_PAGE: usize = 2;

type Wake = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Seats {
    held: usize,
    waiting: Vec<Wake>,
}

pub(crate) struct Family {
    most: usize,
    seats: Mutex<Seats>,
    heap: Option<Arc<AtomicUsize>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

static FAMILIES: LazyLock<Mutex<HashMap<Arc<str>, Weak<Family>>>> = LazyLock::new(Mutex::default);

impl Family {
    pub(crate) fn new(most: usize, heap_mb: Option<usize>) -> Self {
        let heap = heap_mb.map(|mb| HeapShare::budget(mb.saturating_mul(HEAPS_PER_PAGE)));
        Self { most, seats: Mutex::default(), heap }
    }

    pub(crate) fn of(key: Arc<str>, heap_mb: Option<usize>) -> Arc<Family> {
        let mut families = lock(&FAMILIES);
        families.retain(|_, family| family.strong_count() > 0);
        if let Some(family) = families.get(&key).and_then(Weak::upgrade) {
            return family;
        }
        let family = Arc::new(Family::new(SEATS, heap_mb));
        families.insert(key, Arc::downgrade(&family));
        family
    }

    pub(crate) fn seat(self: &Arc<Self>) -> Option<Seat> {
        let mut seats = lock(&self.seats);
        if seats.held >= self.most {
            return None;
        }
        seats.held += 1;
        Some(Seat(self.clone()))
    }

    pub(crate) fn seat_or_wake(self: &Arc<Self>, wake: impl FnOnce() + Send + 'static) -> Option<Seat> {
        let mut seats = lock(&self.seats);
        if seats.held >= self.most {
            seats.waiting.push(Box::new(wake));
            return None;
        }
        seats.held += 1;
        Some(Seat(self.clone()))
    }

    pub(crate) fn heap(&self) -> Option<&Arc<AtomicUsize>> {
        self.heap.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        lock(&self.seats).held
    }
}

pub(crate) struct Seat(Arc<Family>);

impl Drop for Seat {
    fn drop(&mut self) {
        let waiting = {
            let mut seats = lock(&self.0.seats);
            seats.held -= 1;
            std::mem::take(&mut seats.waiting)
        };
        for wake in waiting {
            wake();
        }
    }
}

type Stopper = Box<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Twigs {
    cut: bool,
    twigs: Vec<Weak<Branch>>,
}

pub(crate) struct Branch {
    stop: Stopper,
    twigs: Mutex<Twigs>,
}

impl Branch {
    pub(crate) fn root(stop: impl Fn() + Send + Sync + 'static) -> Arc<Branch> {
        Arc::new(Branch { stop: Box::new(stop), twigs: Mutex::default() })
    }

    pub(crate) fn sprout(self: &Arc<Self>, stop: impl Fn() + Send + Sync + 'static) -> Arc<Branch> {
        let twig = Branch::root(stop);
        let cut = {
            let mut twigs = lock(&self.twigs);
            if !twigs.cut {
                twigs.twigs.retain(|twig| twig.strong_count() > 0);
                twigs.twigs.push(Arc::downgrade(&twig));
            }
            twigs.cut
        };
        if cut {
            twig.cut();
        }
        twig
    }

    pub(crate) fn cut(&self) {
        let Some(first) = Self::fell(&self.twigs) else { return };
        (self.stop)();
        let mut below = first;
        while let Some(twig) = below.pop() {
            let Some(twig) = twig.upgrade() else { continue };
            let Some(more) = Self::fell(&twig.twigs) else { continue };
            (twig.stop)();
            below.extend(more);
        }
    }

    fn fell(twigs: &Mutex<Twigs>) -> Option<Vec<Weak<Branch>>> {
        let mut twigs = lock(twigs);
        if twigs.cut {
            return None;
        }
        twigs.cut = true;
        Some(std::mem::take(&mut twigs.twigs))
    }
}

pub(crate) struct Kin {
    pub(crate) family: Arc<Family>,
    pub(crate) branch: Arc<Branch>,
    pub(crate) seat: Option<Seat>,
    pub(crate) heap: Option<HeapShare>,
}

thread_local! {
    static HERE: RefCell<Option<(Arc<Family>, Arc<Branch>)>> = const { RefCell::new(None) };
}

pub(crate) fn adopt(family: Arc<Family>, branch: Arc<Branch>) {
    HERE.with(|h| *h.borrow_mut() = Some((family, branch)));
}

pub(crate) fn current() -> (Arc<Family>, Arc<Branch>) {
    HERE.with(|h| h.borrow_mut().get_or_insert_with(|| (Arc::new(Family::new(SEATS, None)), Branch::root(|| {}))).clone())
}

pub(crate) fn clear() {
    let here = HERE.with(|h| h.borrow_mut().take());
    drop(here);
}

#[cfg(test)]
#[path = "family_tests.rs"]
mod tests;
