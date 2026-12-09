use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

const POOL_BYTES: usize = 256 << 20;
const PAGE_MOST: usize = 128 << 20;
const PAGE_RESERVE: usize = 32 << 20;
const IDLE: Duration = Duration::from_secs(20);
const WHOLE: Duration = Duration::from_secs(120);
const HEAD: Duration = Duration::from_secs(120);
const STREAM_IDLE: Duration = Duration::from_secs(120);
pub(super) const PAGE_CONNECTIONS: usize = 32;

pub struct Pool {
    most: usize,
    held: AtomicUsize,
}

impl Pool {
    pub const fn new(most: usize) -> Self {
        Self { most, held: AtomicUsize::new(0) }
    }

    pub fn held(&self) -> usize {
        self.held.load(Ordering::Acquire)
    }

    fn take(&self, more: usize) -> bool {
        more == 0 || self.held.try_update(Ordering::AcqRel, Ordering::Acquire, |now| now.checked_add(more).filter(|sum| *sum <= self.most)).is_ok()
    }

    fn give(&self, less: usize) {
        self.held.fetch_sub(less, Ordering::AcqRel);
    }

    pub fn lend(&'static self, size: usize) -> Option<Lent> {
        self.take(size).then(|| Lent { pool: self, size })
    }
}

pub struct Lent {
    pool: &'static Pool,
    size: usize,
}

impl Drop for Lent {
    fn drop(&mut self) {
        self.pool.give(self.size);
    }
}

static POOL: Pool = Pool::new(POOL_BYTES);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Patience {
    pub idle: Duration,
    pub whole: Duration,
    pub head: Duration,
    pub stream_idle: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        Self { idle: IDLE, whole: WHOLE, head: HEAD, stream_idle: STREAM_IDLE }
    }
}

struct Lines {
    free: async_channel::Receiver<()>,
    back: async_channel::Sender<()>,
}

impl Lines {
    fn new(most: usize) -> Self {
        let (back, free) = async_channel::bounded(most.max(1));
        for _ in 0..most.max(1) {
            _ = back.try_send(());
        }
        Self { free, back }
    }
}

pub(super) struct Line(async_channel::Sender<()>);

impl Drop for Line {
    fn drop(&mut self) {
        _ = self.0.try_send(());
    }
}

struct Party {
    pool: &'static Pool,
    most: usize,
    reserve: usize,
    patience: Patience,
    held: Mutex<usize>,
    lines: Lines,
}

#[derive(Clone)]
pub struct Share(Arc<Party>);

#[derive(Debug, PartialEq, Eq)]
pub enum Short {
    Page(usize),
    Runtime(usize),
}

impl std::fmt::Display for Short {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Page(most) => write!(f, "the page already buffers {} MiB of responses", most >> 20),
            Self::Runtime(most) => write!(f, "the runtime's {} MiB for buffered responses beyond each page's own share are in use", most >> 20),
        }
    }
}

impl Share {
    pub fn new(pool: &'static Pool, most: usize, reserve: usize, patience: Patience) -> Self {
        Self(Arc::new(Party { pool, most, reserve: reserve.min(most), patience, held: Mutex::new(0), lines: Lines::new(PAGE_CONNECTIONS) }))
    }

    pub(super) async fn line(&self) -> Line {
        let lines = &self.0.lines;
        lines.free.recv().await.expect("a page's lines live as long as its share");
        Line(lines.back.clone())
    }

    pub fn hold(&self) -> Held {
        Held { share: self.clone(), size: 0 }
    }

    pub fn held(&self) -> usize {
        *self.0.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn patience(&self) -> Patience {
        self.0.patience
    }

    fn grow(&self, more: usize) -> Result<(), Short> {
        let party = &*self.0;
        let mut held = party.held.lock().unwrap_or_else(PoisonError::into_inner);
        let after = held.checked_add(more).filter(|after| *after <= party.most).ok_or(Short::Page(party.most))?;
        let from_pool = after.saturating_sub(party.reserve) - held.saturating_sub(party.reserve);
        if !party.pool.take(from_pool) {
            return Err(Short::Runtime(party.pool.most));
        }
        *held = after;
        Ok(())
    }

    fn shrink(&self, less: usize) {
        let party = &*self.0;
        let mut held = party.held.lock().unwrap_or_else(PoisonError::into_inner);
        let after = held.saturating_sub(less);
        party.pool.give(held.saturating_sub(party.reserve) - after.saturating_sub(party.reserve));
        *held = after;
    }
}

impl Default for Share {
    fn default() -> Self {
        Self::new(&POOL, PAGE_MOST, PAGE_RESERVE, Patience::default())
    }
}

impl std::fmt::Debug for Share {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Share").field("most", &self.0.most).field("held", &self.held()).finish_non_exhaustive()
    }
}

impl PartialEq for Share {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Share {}

pub struct Held {
    share: Share,
    size: usize,
}

impl Held {
    pub fn grow(&mut self, more: usize) -> Result<(), Short> {
        self.share.grow(more)?;
        self.size += more;
        Ok(())
    }

    pub fn size(&self) -> usize {
        self.size
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.share.shrink(self.size);
    }
}

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Held").field("size", &self.size).finish_non_exhaustive()
    }
}

impl PartialEq for Held {
    fn eq(&self, other: &Self) -> bool {
        self.size == other.size
    }
}

impl Eq for Held {}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool(most: usize) -> &'static Pool {
        Box::leak(Box::new(Pool::new(most)))
    }

    #[test]
    fn a_page_gets_its_reserve_whatever_other_pages_hold_and_the_rest_from_the_pool() {
        let pool = pool(10);
        let (greedy, other) = (Share::new(pool, 16, 4, Patience::default()), Share::new(pool, 16, 4, Patience::default()));
        let mut hoard = greedy.hold();
        assert_eq!(hoard.grow(14), Ok(()));
        assert_eq!(pool.held(), 10, "past its reserve a page draws on the pool");
        assert_eq!(hoard.grow(1), Err(Short::Runtime(10)));
        let mut own = other.hold();
        assert_eq!(own.grow(4), Ok(()), "another page still has its reserve");
        assert_eq!(own.grow(1), Err(Short::Runtime(10)));
        drop(hoard);
        assert_eq!((greedy.held(), pool.held()), (0, 0));
        assert_eq!(own.grow(13), Err(Short::Page(16)), "no page holds more than its share");
        assert_eq!(own.grow(10), Ok(()));
        assert_eq!(pool.held(), 10);
        drop(own);
        assert_eq!((other.held(), pool.held()), (0, 0));
    }
}
