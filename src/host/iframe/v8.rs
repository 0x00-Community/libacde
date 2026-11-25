use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::host::rt::{self, Msg};
use crate::host::web::{Grants, HeapGuard, Init};

const STACK: usize = 8 << 20;
const START_WAIT: Duration = Duration::from_secs(10);

pub(super) struct Running {
    tx: Sender<Msg>,
    isolate: v8::IsolateHandle,
    stopping: Arc<AtomicBool>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.isolate.terminate_execution();
        _ = self.tx.send(Msg::Wake);
    }
}

pub(super) fn start(name: String, init: String, grants: Grants, platform: crate::host::platform::Shared) -> Result<Running, String> {
    let (ready, started) = std::sync::mpsc::sync_channel(1);
    let heap = crate::host::web::heap_mb();
    std::thread::Builder::new()
        .name("acde-frame".into())
        .stack_size(STACK)
        .spawn(move || {
            let mut runtime = rt::Runtime::new(heap, &name, platform);
            let isolate = runtime.isolate.thread_safe_handle();
            let stopping = Arc::new(AtomicBool::new(false));
            let reason = Arc::new(Mutex::new(None));
            let guard = HeapGuard::install(&mut runtime, isolate.clone(), reason.clone(), stopping.clone());
            _ = ready.send(Running { tx: runtime.lp.sender(), isolate, stopping: stopping.clone() });
            crate::host::web::run_page(&mut runtime, Init::Frame(init), &[], grants, &stopping);
            drop(runtime);
            drop(guard);
            if let Some(reason) = reason.lock().ok().and_then(|r| r.clone()) {
                log::warn!("[{name}] stopped: {reason}");
            }
        })
        .map_err(|e| e.to_string())?;
    started.recv_timeout(START_WAIT).map_err(|_| "the frame's thread did not start".to_owned())
}
