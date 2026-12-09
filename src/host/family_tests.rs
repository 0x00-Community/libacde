use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use super::*;
use crate::host::worker::{FRAME_HEAP, WORKER_HEAP};

fn counter() -> (Arc<AtomicUsize>, impl Fn() + Clone + Send + Sync + 'static) {
    let count = Arc::new(AtomicUsize::new(0));
    let counted = count.clone();
    (count, move || {
        counted.fetch_add(1, Ordering::SeqCst);
    })
}

#[test]
fn a_family_gives_out_at_most_its_seats_and_takes_each_back_when_dropped() {
    let family = Arc::new(Family::new(3, None));
    let seats: Vec<Seat> = (0..3).map(|_| family.seat().expect("a seat")).collect();
    assert!(family.seat().is_none(), "one realm too many");
    drop(seats);
    assert_eq!(family.held(), 0);
    assert!(family.seat().is_some());
}

#[test]
fn a_realm_waiting_for_a_seat_is_woken_when_a_thread_of_another_realm_gives_one_back() {
    let family = Arc::new(Family::new(1, None));
    let (leave, left) = mpsc::channel::<()>();
    let seat = family.seat().expect("a seat");
    let thread = std::thread::spawn(move || {
        _ = left.recv();
        drop(seat);
    });
    let (woken, wake) = mpsc::channel();
    assert!(family.seat_or_wake(move || _ = woken.send(())).is_none(), "the family is full");
    _ = leave.send(());
    wake.recv_timeout(Duration::from_secs(5)).expect("woken once the other realm's thread gave its seat back");
    thread.join().expect("the thread");
    assert!(family.seat().is_some(), "and the seat is free");
}

#[test]
fn a_page_that_comes_back_under_its_key_still_counts_the_threads_its_last_document_left_running() {
    let key: Arc<str> = Arc::from("test-family-reload");
    let page = Family::of(key.clone(), None);
    let (release, released) = mpsc::channel::<()>();
    let released = Arc::new(std::sync::Mutex::new(released));
    let threads: Vec<_> = (0..SEATS)
        .map(|_| {
            let seat = page.seat().expect("a seat");
            let released = released.clone();
            std::thread::spawn(move || {
                _ = released.lock().expect("lock").recv();
                drop(seat);
            })
        })
        .collect();
    drop(page);
    let reloaded = Family::of(key.clone(), None);
    assert!(reloaded.seat().is_none(), "the reloaded page gets no seat while the old frames' threads still run");
    for _ in 0..SEATS {
        _ = release.send(());
    }
    threads.into_iter().for_each(|thread| thread.join().expect("a thread"));
    assert!(reloaded.seat().is_some(), "their seats come back once the threads end");
    drop(reloaded);
    assert!(Family::of(key, None).seat().is_some());
}

#[test]
fn cutting_a_branch_stops_every_realm_below_it_even_past_one_that_never_acts() {
    let (top, stop_top) = counter();
    let (stuck, stop_stuck) = counter();
    let (below, stop_below) = counter();
    let page = Branch::root(|| {});
    let frame = page.sprout(stop_top);
    let stuck_frame = frame.sprout(stop_stuck);
    let grandchildren: Vec<Arc<Branch>> = (0..3).map(|_| stuck_frame.sprout(stop_below.clone())).collect();
    let worker = stuck_frame.sprout(stop_below.clone());
    frame.cut();
    assert_eq!([top.load(Ordering::SeqCst), stuck.load(Ordering::SeqCst), below.load(Ordering::SeqCst)], [1, 1, 4]);
    frame.cut();
    stuck_frame.cut();
    assert_eq!(below.load(Ordering::SeqCst), 4, "each realm is stopped once");
    drop((grandchildren, worker));
}

#[test]
fn a_realm_that_starts_under_a_cut_branch_is_stopped_at_once() {
    let page = Branch::root(|| {});
    let frame = page.sprout(|| {});
    frame.cut();
    let (late, stop_late) = counter();
    let _twig = frame.sprout(stop_late);
    assert_eq!(late.load(Ordering::SeqCst), 1);
    let (sibling, stop_sibling) = counter();
    let _other = page.sprout(stop_sibling);
    assert_eq!(sibling.load(Ordering::SeqCst), 0, "a sibling of the cut branch runs on");
}

#[test]
fn a_familys_realms_grow_from_one_shared_heap_and_each_stays_under_its_own_ceiling() {
    let family = Family::new(SEATS, Some(32));
    let budget = family.heap().expect("a budget");
    assert_eq!(budget.load(Ordering::SeqCst), 64 << 20, "twice the page's heap for all its frames and workers to grow into");
    let first = HeapShare::seated(budget, FRAME_HEAP, Some(32));
    assert_eq!(first.bytes(), 24 << 20, "a frame starts with its own heap");
    assert_eq!(first.grow(24 << 20), Some(32 << 20), "it grows only up to its ceiling");
    assert_eq!(first.grow(32 << 20), None, "and no further");
    let second = HeapShare::seated(budget, WORKER_HEAP, Some(32));
    assert_eq!(second.grow(16 << 20), Some(24 << 20));
    assert_eq!(second.grow(24 << 20), Some(32 << 20));
    let third = HeapShare::seated(budget, WORKER_HEAP, Some(32));
    assert_eq!(third.grow(16 << 20), Some(24 << 20));
    assert_eq!(third.grow(24 << 20), Some(32 << 20));
    let fourth = HeapShare::seated(budget, WORKER_HEAP, Some(64));
    assert_eq!(fourth.grow(16 << 20), Some(24 << 20));
    assert_eq!(fourth.grow(24 << 20), Some(36 << 20));
    assert_eq!(budget.load(Ordering::SeqCst), 4 << 20);
    assert_eq!(fourth.grow(36 << 20), None, "the family's shared heap is spent");
    drop(first);
    assert_eq!(fourth.grow(36 << 20), Some(48 << 20), "what a realm grew by comes back when it ends");
}
