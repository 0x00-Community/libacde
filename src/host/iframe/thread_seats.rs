use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use super::engine;
use crate::host::family::{Branch, Family, SEATS, Seat};

fn frame_thread(gate: &Arc<RwLock<()>>, seat: Seat) -> std::thread::JoinHandle<()> {
    let gate = gate.clone();
    std::thread::spawn(move || {
        drop(gate.read());
        drop(seat);
    })
}

fn seat_within(family: &Arc<Family>, patience: Duration) -> Option<Seat> {
    let deadline = Instant::now() + patience;
    loop {
        if let Some(seat) = family.seat() {
            return Some(seat);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_removed_frame_holds_its_seat_until_its_thread_has_exited() {
    let family = Family::of(Arc::from("test-frames-removed"), None);
    let page = Branch::root(|| {});
    let gate = Arc::new(RwLock::new(()));
    let closed = gate.write().expect("the gate");
    let threads: Vec<_> = (0..SEATS)
        .map(|_| {
            let thread = frame_thread(&gate, family.seat().expect("a seat while the frames before it are counted"));
            drop(engine::Running::new(page.sprout(|| {})));
            thread
        })
        .collect();
    assert!(family.seat().is_none(), "removing frames whose threads still run frees no seat");
    std::thread::sleep(Duration::from_millis(50));
    assert!(family.seat().is_none(), "still none while every frame's thread is alive");
    drop(closed);
    let all: Vec<Seat> = (0..SEATS).map(|_| seat_within(&family, Duration::from_secs(10)).expect("every exited frame's seat")).collect();
    assert!(family.seat().is_none(), "and never more than the cap");
    drop(all);
    threads.into_iter().for_each(|thread| thread.join().expect("a frame thread"));
}

#[test]
fn a_reloaded_page_still_counts_the_frames_its_last_document_left_running() {
    let key: Arc<str> = Arc::from("test-frames-reload");
    let family = Family::of(key.clone(), None);
    let page = Branch::root(|| {});
    let gate = Arc::new(RwLock::new(()));
    let closed = gate.write().expect("the gate");
    let threads: Vec<_> = (0..SEATS)
        .map(|_| {
            let thread = frame_thread(&gate, family.seat().expect("a seat"));
            drop(engine::Running::new(page.sprout(|| {})));
            thread
        })
        .collect();
    drop((family, page));
    assert!(Family::of(key.clone(), None).seat().is_none(), "the reloaded document gets no seat while the old frames' threads still run");
    drop(closed);
    threads.into_iter().for_each(|thread| thread.join().expect("a frame thread"));
    assert!(Family::of(key, None).seat().is_some(), "their seats come back once the threads end");
}

#[test]
fn removing_a_frame_stops_its_whole_subtree_without_its_own_thread() {
    let stopped = Arc::new(AtomicUsize::new(0));
    let stop = || {
        let stopped = stopped.clone();
        move || _ = stopped.fetch_add(1, Ordering::SeqCst)
    };
    let page = Branch::root(|| {});
    let frame = page.sprout(stop());
    let below: Vec<Arc<Branch>> = (0..3).map(|_| frame.sprout(stop())).collect();
    let deeper: Vec<Arc<Branch>> = below.iter().map(|child| child.sprout(stop())).collect();
    let running = engine::Running::new(frame);
    assert_eq!(stopped.load(Ordering::SeqCst), 0);
    drop(running);
    assert_eq!(stopped.load(Ordering::SeqCst), 7, "the frame, its frames and theirs are all told to stop by the parent");
    drop((below, deeper));
}
