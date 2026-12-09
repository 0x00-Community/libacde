use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use j8::frame::{IsolateHandle, Scope};

use crate::host::binding::{Callback, Error, ErrorKind, Value};

const KILLED: i32 = 137;
const FAILED: i32 = 1;

#[derive(Default)]
pub(crate) struct Stats {
    busy: OnceLock<super::tasks::Busy>,
    tid: AtomicI32,
    threads: Arc<crate::host::web::Threads>,
}

impl Stats {
    pub(super) fn adopt(&self) {
        self.tid.store(crate::host::web::current_tid(), Ordering::Relaxed);
        _ = self.busy.set(super::tasks::busy());
        THREADS.with(|t| *t.borrow_mut() = Some(self.threads.clone()));
    }

    pub(crate) fn busy_ms(&self) -> f64 {
        self.busy.get().map_or(0.0, |busy| busy.ms() as f64)
    }

    pub(crate) fn cpu_ms(&self) -> f64 {
        let tid = self.tid.load(Ordering::Relaxed);
        let page = if tid == 0 { 0 } else { crate::host::web::thread_cpu_ns(tid) };
        (page + self.threads.cpu_ns()) as f64 / 1e6
    }
}

#[derive(Default)]
struct Halt {
    isolate: Option<IsolateHandle>,
}

#[derive(Default)]
pub(crate) struct Stop {
    halt: Mutex<Halt>,
    stopping: Arc<AtomicBool>,
    memory: AtomicBool,
}

impl Stop {
    pub(crate) fn kill(&self, mailbox: &Mailbox) {
        self.stopping.store(true, Ordering::SeqCst);
        if let Ok(halt) = self.halt.lock()
            && let Some(isolate) = &halt.isolate
        {
            isolate.terminate();
        }
        Inbox::close(mailbox);
    }

    pub(super) fn adopt(&self, isolate: IsolateHandle) {
        let Ok(mut halt) = self.halt.lock() else { return };
        if self.stopping.load(Ordering::SeqCst) {
            isolate.terminate();
        }
        halt.isolate = Some(isolate);
    }

    pub(super) fn out_of_memory(&self, mailbox: &Mailbox) -> bool {
        let first = !self.memory.swap(true, Ordering::SeqCst);
        self.stopping.store(true, Ordering::SeqCst);
        Inbox::close(mailbox);
        first
    }

    pub(super) fn stopping(&self) -> Arc<AtomicBool> {
        self.stopping.clone()
    }

    fn stopped(&self) -> Option<(i32, Option<String>)> {
        if self.memory.load(Ordering::SeqCst) {
            return Some((KILLED, Some("memory".to_owned())));
        }
        self.stopping.load(Ordering::SeqCst).then_some((KILLED, None))
    }
}

thread_local! {
    static THREADS: RefCell<Option<Arc<crate::host::web::Threads>>> = const { RefCell::new(None) };
}

pub(super) fn threads() -> Option<Arc<crate::host::web::Threads>> {
    THREADS.with(|t| t.borrow().clone())
}

pub(crate) fn start(mut start: super::Start, ended: impl FnOnce(i32, Option<String>) + Send + 'static) -> std::io::Result<std::thread::JoinHandle<()>> {
    let (name, stop) = (start.name.clone(), start.stop.clone());
    let seat = start.kin.as_mut().and_then(|kin| kin.seat.take());
    std::thread::Builder::new().name("acde-j8".into()).spawn(move || {
        log::info!("[{name}] the page runs on j8");
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| super::run(start)));
        let (code, reason) = stop.stopped().unwrap_or_else(|| {
            let (code, reason) = match outcome {
                Ok(Ok(())) => (0, None),
                Ok(Err(reason)) => (FAILED, Some(reason)),
                Err(_) => (KILLED, Some("panic on the j8 thread".to_owned())),
            };
            if let Some(reason) = &reason {
                log::error!("[{name}] {reason}");
            }
            (code, reason)
        });
        ended(code, reason);
        drop(seat);
    })
}

#[derive(Default)]
pub(crate) struct Inbox {
    callback: Option<Callback>,
    queued: Vec<Vec<Value>>,
    close: Option<Box<dyn Fn() + Send>>,
    closed: bool,
}

pub(crate) type Mailbox = Arc<Mutex<Inbox>>;

impl Inbox {
    pub(crate) fn deliver(mailbox: &Mailbox, args: Vec<Value>) {
        let Ok(mut inbox) = mailbox.lock() else { return };
        if inbox.closed {
            return;
        }
        match &inbox.callback {
            Some(callback) => {
                callback.call(args);
            }
            None => inbox.queued.push(args),
        }
    }

    pub(crate) fn listen(mailbox: &Mailbox, callback: Callback) {
        let Ok(mut inbox) = mailbox.lock() else { return };
        for args in std::mem::take(&mut inbox.queued) {
            callback.call(args);
        }
        inbox.callback = Some(callback);
    }

    pub(super) fn adopt(mailbox: &Mailbox) {
        let Ok(mut inbox) = mailbox.lock() else { return };
        let close = super::tasks::closer();
        if inbox.closed {
            close();
        }
        inbox.close = Some(Box::new(close));
    }

    pub(crate) fn close(mailbox: &Mailbox) {
        let Ok(mut inbox) = mailbox.lock() else { return };
        inbox.closed = true;
        inbox.callback = None;
        inbox.queued.clear();
        if let Some(close) = &inbox.close {
            close();
        }
    }
}

thread_local! {
    static PORT: RefCell<Option<(Mailbox, Option<Callback>)>> = const { RefCell::new(None) };
}

pub(super) fn adopt(mailbox: Mailbox, upstream: Option<Callback>) {
    Inbox::adopt(&mailbox);
    PORT.with(|p| *p.borrow_mut() = Some((mailbox, upstream)));
}

pub(super) fn clear() {
    THREADS.with(|t| t.borrow_mut().take());
    let port = PORT.with(|p| p.borrow_mut().take());
    if let Some((mailbox, _)) = &port
        && let Ok(mut inbox) = mailbox.lock()
    {
        inbox.closed = true;
        inbox.callback = None;
        inbox.close = None;
    }
    drop(port);
}

fn post(message: Vec<u8>) -> Result<Value, Error> {
    let sent = PORT.with(|p| p.borrow().as_ref().and_then(|(_, upstream)| upstream.as_ref().map(|upstream| upstream.call(vec![message.into()]))));
    if sent != Some(true) {
        log::debug!("j8: a message to the launcher was dropped (no launcher)");
    }
    Ok(Value::Undefined)
}

fn on_message(callback: Option<Callback>) -> Result<Value, Error> {
    let Some(callback) = callback else { return Err(Error::new(ErrorKind::Type, "port.onMessage: not a function")) };
    if let Some(mailbox) = PORT.with(|p| p.borrow().as_ref().map(|(mailbox, _)| mailbox.clone())) {
        Inbox::listen(&mailbox, callback);
    }
    Ok(Value::Undefined)
}

crate::host::binding::natives! { pub(super) PORT_NATIVES:
    "post" => fn post_native(args) { post(args.bytes(0).unwrap_or_default()) }
    "onMessage" => fn on_message_native(args) { on_message(args.callback(0)) }
}

pub(super) fn install(a: &mut Scope<'_, '_>) {
    let natives = j8::Glue::natives(a);
    let port = a.object();
    let installed = super::dom::install(a, port, PORT_NATIVES).and_then(|()| a.set_named(natives.into(), "port", port.into()));
    if installed.is_err() {
        _ = a.take_exception();
        log::error!("j8: the port natives could not be installed");
    }
}
