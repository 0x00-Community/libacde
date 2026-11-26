use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub type Sink = Arc<dyn Fn(String) + Send + Sync>;

pub(super) enum Posted {
    Connect(u32, Sink),
    Message(u32, String),
    Page(u32, String),
    ExpectHandler,
    Disconnect(u32),
}

#[derive(Default)]
pub(super) struct Pending {
    queue: Mutex<VecDeque<Posted>>,
    ready: Condvar,
}

impl Pending {
    fn push(&self, posted: Posted) -> bool {
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let first = queue.is_empty();
        queue.push_back(posted);
        self.ready.notify_all();
        first
    }

    pub(super) fn pop(&self) -> Option<Posted> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
    }

    pub(super) fn wait(&self, timeout: Duration) {
        let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        drop(self.ready.wait_timeout_while(queue, timeout, |q| q.is_empty()));
    }

    #[cfg(feature = "engine-v8")]
    pub(super) fn take_pauses(&self) -> Vec<(u32, String)> {
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let mut pauses = Vec::new();
        queue.retain(|posted| match posted {
            Posted::Message(id, text) if method(text) == Some(PAUSE) => {
                pauses.push((*id, text.clone()));
                false
            }
            _ => true,
        });
        pauses
    }
}

pub(super) const PAUSE: &str = "Debugger.pause";

pub(super) fn method(text: &str) -> Option<&str> {
    let start = text.find("\"method\"")? + 8;
    let rest = text[start..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    rest.split('"').next()
}

pub(super) trait Engine: Send + Sync {
    fn wake(&self);
    fn interrupt(&self);
}

#[derive(Clone)]
pub struct Remote {
    pending: Arc<Pending>,
    next: Arc<AtomicU32>,
    engine: Arc<dyn Engine>,
}

impl Remote {
    pub(super) fn new(engine: Arc<dyn Engine>) -> Self {
        Self { pending: Arc::default(), next: Arc::new(AtomicU32::new(1)), engine }
    }

    pub(super) fn pending(&self) -> &Arc<Pending> {
        &self.pending
    }

    pub fn connect(&self, sink: Sink) -> u32 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.post(Posted::Connect(id, sink));
        id
    }

    pub fn send(&self, session: u32, message: String) {
        let pause = method(&message) == Some(PAUSE);
        self.post(Posted::Message(session, message));
        if pause {
            self.engine.interrupt();
        }
    }

    pub fn page(&self, session: u32, message: String) {
        self.post(Posted::Page(session, message));
    }

    pub fn disconnect(&self, session: u32) {
        self.post(Posted::Disconnect(session));
    }

    pub fn expect_handler(&self) {
        self.post(Posted::ExpectHandler);
    }

    fn post(&self, posted: Posted) {
        if self.pending.push(posted) {
            self.engine.wake();
        }
    }
}

pub(super) const PAUSE_POLL: Duration = Duration::from_millis(100);

static RELEASED: AtomicBool = AtomicBool::new(false);

pub fn release_pauses() {
    RELEASED.store(true, Ordering::SeqCst);
}

pub(super) fn released() -> bool {
    RELEASED.load(Ordering::SeqCst)
}
