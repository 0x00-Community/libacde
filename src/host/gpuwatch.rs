use std::cell::RefCell;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use crate::gpu::Gpu;
use crate::host::binding::Callback;

const REPLACEMENT_WAIT: Duration = Duration::from_secs(30);

struct Watch {
    callback: Mutex<Callback>,
    listener: Mutex<Option<(Weak<Gpu>, u64)>>,
}

impl Watch {
    fn notify(&self, kind: &str) {
        lock(&self.callback).call(vec![kind.into()]);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

thread_local! {
    static WATCH: RefCell<Option<Arc<Watch>>> = const { RefCell::new(None) };
}

pub fn watch(callback: Callback) {
    if let Some(watch) = WATCH.with(|w| w.borrow().clone()) {
        *lock(&watch.callback) = callback;
        return;
    }
    let watch = Arc::new(Watch { callback: Mutex::new(callback), listener: Mutex::default() });
    WATCH.with(|w| *w.borrow_mut() = Some(watch.clone()));
    if let Some(gpu) = Gpu::shared() {
        listen(&watch, &gpu);
    }
}

fn listen(watch: &Arc<Watch>, gpu: &Arc<Gpu>) {
    let (me, weak) = (Arc::downgrade(watch), Arc::downgrade(gpu));
    let id = gpu.on_lost(move |_| {
        let Some(watch) = me.upgrade() else { return };
        watch.notify("lost");
        let weak = weak.clone();
        let spawned = std::thread::Builder::new().name("acde-gpu-watch".into()).spawn(move || {
            let Some(lost) = weak.upgrade() else { return };
            if let Some(now) = Gpu::replacement(&lost, REPLACEMENT_WAIT) {
                listen(&watch, &now);
                watch.notify("restored");
            }
        });
        if let Err(e) = spawned {
            log::warn!("waiting for a new GPU device for canvases: {e}");
        }
    });
    let old = lock(&watch.listener).replace((Arc::downgrade(gpu), id));
    forget(old);
}

fn forget(listener: Option<(Weak<Gpu>, u64)>) {
    if let Some((gpu, id)) = listener
        && let Some(gpu) = gpu.upgrade()
    {
        gpu.forget_lost(id);
    }
}

pub fn clear() {
    if let Some(watch) = WATCH.with(|w| w.borrow_mut().take()) {
        forget(lock(&watch.listener).take());
    }
}
