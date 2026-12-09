use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use super::{MAX_FRAMES, engine, link};
use crate::host::j8web::spawn::{Mailbox, Stop};

fn frame_thread(gate: &Arc<RwLock<()>>) -> std::thread::JoinHandle<()> {
    let gate = gate.clone();
    std::thread::spawn(move || drop(gate.read()))
}

fn seat_within(tree: &Arc<link::Tree>, patience: Duration) -> Option<link::Seat> {
    let deadline = Instant::now() + patience;
    loop {
        if let Some(seat) = tree.seat(MAX_FRAMES) {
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
    link::clear();
    let tree = link::tree();
    let gate = Arc::new(RwLock::new(()));
    let closed = gate.write().expect("the gate");
    for _ in 0..MAX_FRAMES {
        let seat = tree.seat(MAX_FRAMES).expect("a seat while the frames before it are counted");
        let running = engine::Running::new(Arc::new(Stop::default()), Mailbox::default(), seat, frame_thread(&gate));
        drop(running);
    }
    assert!(tree.seat(MAX_FRAMES).is_none(), "removing frames whose threads still run frees no seat");
    std::thread::sleep(Duration::from_millis(50));
    assert!(tree.seat(MAX_FRAMES).is_none(), "still none while every frame's thread is alive");
    drop(closed);
    let again = seat_within(&tree, Duration::from_secs(10));
    assert!(again.is_some(), "a seat comes back once a removed frame's thread has exited");
    let all: Vec<link::Seat> = std::iter::once(again.expect("checked"))
        .chain((1..MAX_FRAMES).map(|_| seat_within(&tree, Duration::from_secs(10)).expect("every exited frame's seat")))
        .collect();
    assert!(tree.seat(MAX_FRAMES).is_none(), "and never more than the cap");
    drop(all);
    link::clear();
}

#[test]
fn a_frame_whose_thread_ends_first_frees_its_seat_once_it_is_removed() {
    link::clear();
    let tree = link::tree();
    let seat = tree.seat(MAX_FRAMES).expect("a seat");
    let thread = std::thread::spawn(|| {});
    while !thread.is_finished() {
        std::thread::sleep(Duration::from_millis(1));
    }
    let running = engine::Running::new(Arc::new(Stop::default()), Mailbox::default(), seat, thread);
    let held: Vec<link::Seat> = (1..MAX_FRAMES).map(|_| tree.seat(MAX_FRAMES).expect("a seat")).collect();
    assert!(tree.seat(MAX_FRAMES).is_none(), "a live element keeps its seat even when its thread has ended");
    drop(running);
    assert!(tree.seat(MAX_FRAMES).is_some(), "removing it frees the seat at the next count");
    drop(held);
    link::clear();
}
