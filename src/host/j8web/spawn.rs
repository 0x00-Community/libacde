use std::cell::RefCell;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};

use j8::frame::Scope;

use crate::host::bind;
use crate::host::binding::{Callback, Error, ErrorKind, Value};
use crate::host::rt::{self, Msg};

const KILLED: i32 = 137;
const FAILED: i32 = 1;

fn app_window(scope: &mut v8::PinScope, init: v8::Local<v8::Object>) -> bool {
    let kind = bind::get(scope, init, "kind").map(|kind| kind.to_rust_string_lossy(scope));
    kind.as_deref() == Some("window") && bind::get(scope, init, "app").is_some_and(|app| app.is_object())
}

fn token(scope: &mut v8::PinScope, init: v8::Local<v8::Object>) -> Option<u64> {
    let token = v8::Local::<v8::BigInt>::try_from(bind::get(scope, init, "token")?).ok()?;
    let (token, lossless) = token.u64_value();
    lossless.then_some(token)
}

fn init_json(scope: &mut v8::PinScope, init: v8::Local<v8::Object>, decimal: u64) -> Option<String> {
    let key = bind::string(scope, "token");
    let token = init.get(scope, key.into())?;
    let decimal = bind::string(scope, &decimal.to_string());
    init.set(scope, key.into(), decimal.into());
    let json = v8::json::stringify(scope, init.into()).map(|json| json.to_rust_string_lossy(scope));
    init.set(scope, key.into(), token);
    json
}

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

    fn busy_ms(&self) -> f64 {
        self.busy.get().map_or(0.0, |busy| busy.ms() as f64)
    }

    fn cpu_ms(&self) -> f64 {
        let tid = self.tid.load(Ordering::Relaxed);
        let page = if tid == 0 { 0 } else { crate::host::web::thread_cpu_ns(tid) };
        (page + self.threads.cpu_ns()) as f64 / 1e6
    }
}

struct Page {
    mailbox: Mailbox,
    _on_message: Option<Arc<bind::SendFunction>>,
    stats: Arc<Stats>,
}

thread_local! {
    static PAGES: RefCell<bind::Slab<Page>> = RefCell::default();
    static THREADS: RefCell<Option<Arc<crate::host::web::Threads>>> = const { RefCell::new(None) };
}

pub(super) fn threads() -> Option<Arc<crate::host::web::Threads>> {
    THREADS.with(|t| t.borrow().clone())
}

fn page<R>(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, f: impl FnOnce(&Page) -> R) -> Option<R> {
    let id = args.data().uint32_value(scope)?;
    PAGES.with(|p| p.borrow().get(&id).map(f))
}

fn post_to_page(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let Some(mailbox) = page(scope, &args, |p| p.mailbox.clone()) else { return };
    let message = crate::host::binding::v8::input(scope, args.get(0), crate::host::binding::DEPTH);
    Inbox::deliver(&mailbox, vec![crate::host::binding::Value::from(message)]);
}

fn terminate(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let Some(mailbox) = page(scope, &args, |p| p.mailbox.clone()) else { return };
    Inbox::close(&mailbox);
}

fn busy_ms(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    rv.set_double(page(scope, &args, |p| p.stats.busy_ms()).unwrap_or(0.0));
}

fn cpu_ms(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    rv.set_double(page(scope, &args, |p| p.stats.cpu_ms()).unwrap_or(0.0));
}

fn ended(page: u32, on_exit: bind::SendFunction, code: i32, reason: Option<String>) -> Msg {
    Msg::Task(Box::new(move |scope| {
        let gone = PAGES.with(|p| p.borrow_mut().remove(&page));
        drop(gone);
        let code = v8::Integer::new(scope, code).into();
        let reason: v8::Local<v8::Value> = match &reason {
            Some(reason) => bind::string(scope, reason).into(),
            None => v8::null(scope).into(),
        };
        bind::call(scope, &on_exit.0, &[code, reason]);
        rt::current().keep_alive(false);
    }))
}

pub(crate) fn spawn_web(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, rv: &mut v8::ReturnValue) -> bool {
    let Ok(init) = v8::Local::<v8::Object>::try_from(args.get(1)) else { return false };
    if !app_window(scope, init) {
        return false;
    }
    let Some(token) = token(scope, init) else { return false };
    let (Some(json), Ok(on_exit)) = (init_json(scope, init, token), v8::Local::<v8::Function>::try_from(args.get(5))) else {
        return false;
    };
    let on_exit = bind::SendFunction(v8::Global::new(scope, on_exit));
    let name = bind::arg_string(scope, args, 0);
    let grants = crate::host::web::grants_of(scope, args);
    let broker = rt::current();
    let env = bind::own_string_pairs(scope, args.get(3));
    let on_message = v8::Local::<v8::Function>::try_from(args.get(4)).ok().map(|f| Arc::new(bind::SendFunction(v8::Global::new(scope, f))));
    let mailbox = Mailbox::default();
    let page = PAGES.with(|p| p.borrow_mut().next_id());
    let upstream = on_message.as_ref().map(|on_message| Upstream { tx: broker.sender(), on_message: on_message.clone() });
    let stats = Arc::new(Stats::default());
    PAGES.with(|p| p.borrow_mut().insert(page, Page { mailbox: mailbox.clone(), _on_message: on_message, stats: stats.clone() }));
    let start = super::Start { name: name.clone(), init: json, env, mailbox, upstream, platform: broker.platform(), grants: Some(grants), stats };
    let tx = broker.sender();
    let spawned = std::thread::Builder::new().name("acde-j8".into()).spawn(move || {
        log::info!("[{name}] the page runs on j8");
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| super::run(start)));
        let (code, reason) = match outcome {
            Ok(Ok(())) => (0, None),
            Ok(Err(reason)) => (FAILED, Some(reason)),
            Err(_) => (KILLED, Some("panic on the j8 thread".to_owned())),
        };
        if let Some(reason) = &reason {
            log::error!("[{name}] {reason}");
        }
        _ = tx.send(ended(page, on_exit, code, reason));
    });
    if let Err(e) = spawned {
        bind::throw_error(scope, &format!("spawnWeb: {e}"));
        return true;
    }
    broker.keep_alive(true);
    let handle = v8::Object::new(scope);
    let data: v8::Local<v8::Value> = v8::Integer::new_from_unsigned(scope, page).into();
    crate::methods!(scope, handle, data = data;
        "post" => post_to_page,
        "terminate" => terminate,
        "busyMs" => busy_ms,
        "cpuMs" => cpu_ms,
    );
    rv.set(handle.into());
    true
}

#[derive(Default)]
pub(crate) struct Inbox {
    callback: Option<Callback>,
    queued: Vec<Vec<Value>>,
    close: Option<Box<dyn Fn() + Send>>,
    closed: bool,
}

pub(crate) type Mailbox = Arc<Mutex<Inbox>>;

pub(crate) struct Upstream {
    pub tx: Sender<Msg>,
    pub on_message: Arc<bind::SendFunction>,
}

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
        if let Ok(mut inbox) = mailbox.lock() {
            inbox.close = Some(Box::new(super::tasks::closer()));
        }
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
    static PORT: RefCell<Option<(Mailbox, Option<Upstream>)>> = const { RefCell::new(None) };
}

pub(super) fn adopt(mailbox: Mailbox, upstream: Option<Upstream>) {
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

fn post(message: Value) -> Result<Value, Error> {
    let sent = PORT.with(|p| {
        let port = p.borrow();
        let Some((_, Some(upstream))) = port.as_ref() else { return false };
        let on_message = upstream.on_message.clone();
        upstream
            .tx
            .send(Msg::Task(Box::new(move |scope| {
                let message = crate::host::binding::v8::to_v8(scope, message);
                bind::call(scope, &on_message.0, &[message]);
            })))
            .is_ok()
    });
    if !sent {
        log::debug!("j8: a message to the broker was dropped (no broker)");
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
    "post" => fn post_native(args) { post(Value::from(args.input(0))) }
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
