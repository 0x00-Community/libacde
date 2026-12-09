use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct Probe;

thread_local! {
    static LARGEST: Cell<Option<usize>> = const { Cell::new(None) };
}

fn note(size: usize) {
    let _ = LARGEST.try_with(|largest| {
        if largest.get().is_some_and(|most| size > most) {
            largest.set(Some(size));
        }
    });
}

unsafe impl GlobalAlloc for Probe {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        unsafe { System.dealloc(at, layout) }
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note(new_size);
        unsafe { System.realloc(at, layout, new_size) }
    }
}

#[global_allocator]
static PROBE: Probe = Probe;

pub(crate) fn largest_allocation<R>(run: impl FnOnce() -> R) -> (R, usize) {
    LARGEST.with(|largest| largest.set(Some(0)));
    let result = run();
    (result, LARGEST.with(|largest| largest.replace(None)).unwrap_or(0))
}

#[test]
fn the_largest_block_this_thread_allocates_is_seen() {
    let (kept, largest) = largest_allocation(|| (vec![0u8; 3 << 20], Vec::<u8>::with_capacity(1 << 10)));
    assert_eq!(largest, 3 << 20);
    drop(kept);
    let (_, none) = largest_allocation(|| 7);
    assert_eq!(none, 0);
    let other = std::thread::spawn(|| largest_allocation(|| std::thread::spawn(|| vec![0u8; 5 << 20]).join().map(|v| v.len())));
    let (_, elsewhere) = other.join().unwrap();
    assert!(elsewhere < 5 << 20, "another thread's blocks are not counted");
}
