use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{Grants, Threads, current_tid, grants_of, thread_cpu_ns};
use crate::host::bind;
use crate::host::binding::Slab;
use crate::host::rt::{self, Msg};

struct Handle {
    tx: Sender<Msg>,
    isolate: v8::IsolateHandle,
    stopping: Arc<AtomicBool>,
    killed: Arc<AtomicBool>,
    busy: Arc<AtomicU64>,
    tid: i32,
    threads: Arc<Threads>,
}

impl Handle {
    fn cpu_ms(&self) -> f64 {
        (thread_cpu_ns(self.tid) + self.threads.cpu_ns()) as f64 / 1e6
    }
}

pub(crate) fn init_json(scope: &mut v8::PinScope, init: v8::Local<v8::Value>) -> Option<serde_json::Value> {
    let init = v8::Local::<v8::Object>::try_from(init).ok()?;
    let key = bind::string(scope, "token");
    let token = init.get(scope, key.into())?;
    if let Ok(big) = v8::Local::<v8::BigInt>::try_from(token) {
        let decimal = bind::string(scope, &big.u64_value().0.to_string());
        init.set(scope, key.into(), decimal.into());
    }
    let json = v8::json::stringify(scope, init.into()).map(|json| json.to_rust_string_lossy(scope));
    init.set(scope, key.into(), token);
    serde_json::from_str(&json?).ok()
}

pub(crate) fn v8_grants_of(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments) -> Grants {
    let wanted = v8::json::stringify(scope, args.get(6)).map(|json| json.to_rust_string_lossy(scope));
    let wanted = wanted.and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default();
    grants_of(&init_json(scope, args.get(1)).unwrap_or_default(), &wanted)
}

impl Grants {
    fn install<'s>(self, scope: &mut v8::PinScope<'s, '_>, natives: v8::Local<'s, v8::Object>) {
        use crate::host::binding::v8::add;
        if self.capture.any() {
            crate::host::capture::adopt(self.capture, self.app.as_deref());
            add(scope, natives, "capture", crate::host::capture::CAPTURE);
        }
        add(scope, natives, "device", crate::host::device::DEVICE);
        crate::host::webnative::adopt(self.app, crate::host::rt::current().platform());
        crate::host::backend::adopt(self.backend);
        add(scope, natives, "backend", crate::host::backend::BACKEND);
        if let Some(place) = self.storage {
            let cache = place.dir.as_ref().and_then(|_| crate::host::code_cache::Store::for_partition(&place.key));
            crate::host::code_cache::use_store(cache);
            let lease = crate::host::storage::adopt(place);
            let storage = add(scope, natives, "storage", crate::host::storage::STORAGE);
            add(scope, storage, "local", crate::host::storage::LOCAL);
            crate::host::storage::idb::adopt(lease.clone());
            add(scope, storage, "idb", crate::host::storage::idb::IDB);
            crate::host::storage::caches::adopt(lease);
            add(scope, storage, "caches", crate::host::storage::caches::CACHES);
            add(scope, storage, "cookies", crate::host::storage::COOKIES);
        }
        if let Some(workspace) = self.fs {
            crate::host::capabilities::fs::adopt(workspace);
            add(scope, natives, "fs", crate::host::capabilities::fs::FS);
        }
        crate::host::picker::adopt_picker(self.picker);
        add(scope, natives, "picker", crate::host::picker::PICKER_NATIVES);
        if let Some(terminals) = self.terminal {
            crate::host::capabilities::terminal::adopt(terminals);
            add(scope, natives, "terminal", crate::host::capabilities::terminal::TERMINAL);
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(networks) = self.network {
            crate::host::capabilities::network::adopt(networks);
            add(scope, natives, "network", crate::host::capabilities::network::NETWORK);
        }
        #[cfg(target_os = "linux")]
        if let Some(office) = self.office {
            crate::host::capabilities::office::adopt(office);
            add(scope, natives, "office", crate::host::capabilities::office::OFFICE);
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(access) = self.system {
            let values = crate::host::capabilities::system::adopt(access);
            let system = add(scope, natives, "system", crate::host::capabilities::system::SYSTEM);
            crate::host::binding::v8::set_values(scope, system, values);
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(processes) = self.processes {
            let values = crate::host::capabilities::processes::adopt(processes);
            let object = add(scope, natives, "processes", crate::host::capabilities::processes::PROCESSES);
            crate::host::binding::v8::set_values(scope, object, values);
        }
        #[cfg(target_os = "linux")]
        if let Some(bluetooth) = self.bluetooth {
            crate::host::capabilities::hardware::bluetooth::adopt(bluetooth);
            add(scope, natives, "bluetooth", crate::host::capabilities::hardware::bluetooth::BLUETOOTH);
        }
        #[cfg(target_os = "linux")]
        if let Some(sounds) = self.audio {
            crate::host::capabilities::hardware::sound::adopt(sounds);
            add(scope, natives, "sound", crate::host::capabilities::hardware::sound::SOUND);
        }
        #[cfg(target_os = "linux")]
        if let Some(devices) = self.devices {
            crate::host::capabilities::hardware::devices::adopt(devices);
            add(scope, natives, "devices", crate::host::capabilities::hardware::devices::DEVICES);
        }
        #[cfg(target_os = "linux")]
        if let Some(power) = self.power {
            crate::host::capabilities::hardware::power::adopt(power);
            add(scope, natives, "power", crate::host::capabilities::hardware::power::POWER);
        }
        if let Some(input) = self.input {
            crate::host::capabilities::hardware::input::adopt(input);
            add(scope, natives, "input", crate::host::capabilities::hardware::input::INPUT);
        }
        if let Some((display, power)) = self.display {
            crate::host::capabilities::hardware::display::adopt(display, power);
            add(scope, natives, "display", crate::host::capabilities::hardware::display::DISPLAY);
        }
    }
}

thread_local! {
    static LIVE: RefCell<Slab<Handle>> = RefCell::default();
    static UPSTREAM: RefCell<Option<(Sender<Msg>, Arc<bind::SendFunction>)>> = const { RefCell::new(None) };
}

crate::host::realm::realm_local! {
    static ON_MESSAGE: RefCell<Option<v8::Global<v8::Function>>> = const { RefCell::new(None) };
}

fn call_with(scope: &mut v8::PinScope, function: &v8::Global<v8::Function>, bytes: &[u8]) {
    if let Some(value) = crate::host::host::deserialize_bytes(scope, bytes) {
        bind::call(scope, function, &[value]);
    }
}

struct Spec {
    name: String,
    init: Vec<u8>,
    heap_mb: f64,
    env: Vec<(String, String)>,
    grants: Grants,
}

impl Spec {
    const STACK: usize = 8 << 20;
    const START_WAIT: Duration = Duration::from_secs(10);
    const KILLED: i32 = 137;
    const PANICKED: i32 = 134;

    fn spawn(self, id: u32, on_message: Arc<bind::SendFunction>, on_exit: bind::SendFunction, broker: Sender<Msg>) -> Result<Handle, String> {
        let (ready, started) = std::sync::mpsc::sync_channel(1);
        let dead = Arc::new(AtomicBool::new(false));
        let name = self.name.clone();
        let platform = rt::current().platform();
        std::thread::Builder::new()
            .name("acde".into())
            .stack_size(Self::STACK)
            .spawn(move || {
                UPSTREAM.with(|u| *u.borrow_mut() = Some((broker.clone(), on_message.clone())));
                let (code, reason) = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.run(dead.clone(), &ready, platform))) {
                    Ok(ended) => ended,
                    Err(panic) => {
                        let message =
                            panic.downcast_ref::<&str>().map(|s| (*s).to_owned()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_default();
                        log::error!("[{name}] panic: {message}");
                        (Self::PANICKED, Some(format!("panic: {message}")))
                    }
                };
                UPSTREAM.with(|u| u.borrow_mut().take());
                crate::host::webnative::release_surface();
                let killed = dead.load(Ordering::SeqCst);
                let (code, reason) = if killed { (Self::KILLED, None) } else { (code, reason) };
                _ = broker.send(Msg::Task(Box::new(move |scope| {
                    let _on_message = on_message;
                    LIVE.with(|l| l.borrow_mut().remove(&id));
                    let code = v8::Integer::new(scope, code).into();
                    let reason: v8::Local<v8::Value> = match &reason {
                        Some(r) => bind::string(scope, r).into(),
                        None => v8::null(scope).into(),
                    };
                    bind::call(scope, &on_exit.0, &[code, reason]);
                    rt::current().keep_alive(false);
                })));
            })
            .map_err(|e| format!("spawnWeb: {e}"))?;
        started.recv_timeout(Self::START_WAIT).map_err(|_| "spawnWeb: the web thread did not start".to_owned())
    }

    fn run(self, killed: Arc<AtomicBool>, ready: &std::sync::mpsc::SyncSender<Handle>, platform: crate::host::platform::Shared) -> (i32, Option<String>) {
        let heap = (self.heap_mb > 0.0).then_some(self.heap_mb as usize);
        HEAP_MB.with(|h| h.set(heap));
        let mut runtime = rt::Runtime::new(heap, &self.name, platform);
        let isolate = runtime.isolate.thread_safe_handle();
        let reason = Arc::new(Mutex::new(None::<String>));
        let stopping = Arc::new(AtomicBool::new(false));
        crate::host::inspector::stop_when(stopping.clone());
        let guard = HeapGuard::install(&mut runtime, isolate.clone(), reason.clone(), stopping.clone());
        let tid = current_tid();
        let threads = Arc::new(Threads::default());
        THREADS.with(|t| *t.borrow_mut() = Some(threads.clone()));
        _ = ready.send(Handle { tx: runtime.lp.sender(), isolate, stopping: stopping.clone(), killed, busy: runtime.lp.busy(), tid, threads });
        let code = run_page(&mut runtime, Init::Page(self.init), &self.env, self.grants, &stopping);
        drop(runtime);
        drop(guard);
        let reason = reason.lock().ok().and_then(|r| r.clone());
        (if reason.is_some() { Self::KILLED } else { code }, reason)
    }
}

fn clear_page() {
    ON_MESSAGE.with(|m| *m.borrow_mut() = None);
    crate::host::worker::clear();
    crate::host::codecs::clear();
    crate::host::iframe::clear();
    crate::host::webnative::clear();
    crate::host::backend::clear();
    crate::host::dom::clear_loads();
    crate::host::offload::clear();
    crate::host::binding::v8::clear();
    crate::host::storage::idb::clear();
    crate::host::storage::caches::clear();
    crate::host::storage::clear();
    crate::host::host::clear();
    crate::host::audio::clear();
    crate::host::capture::clear();
    crate::host::device::clear();
    crate::host::webgl::clear();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    crate::host::webgpu::clear();
    #[cfg(target_os = "linux")]
    crate::host::capabilities::hardware::bluetooth::clear();
    #[cfg(target_os = "linux")]
    crate::host::capabilities::hardware::sound::clear();
    #[cfg(target_os = "linux")]
    crate::host::capabilities::hardware::devices::clear();
    #[cfg(target_os = "linux")]
    crate::host::capabilities::hardware::power::clear();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    crate::host::capabilities::processes::clear();
    crate::host::capabilities::hardware::input::clear();
    crate::host::capabilities::hardware::display::clear();
    bind::clear_promises();
}

pub fn spawn_web(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let name = bind::arg_string(scope, &args, 0);
    let Some(init) = crate::host::host::serialize_value(scope, args.get(1)) else { return };
    let heap_mb = bind::arg_f64(scope, &args, 2);
    let env = bind::own_string_pairs(scope, args.get(3));
    let (Ok(on_message), Ok(on_exit)) = (v8::Local::<v8::Function>::try_from(args.get(4)), v8::Local::<v8::Function>::try_from(args.get(5))) else {
        return bind::throw_type_error(scope, "spawnWeb: onMessage and onExit must be functions");
    };
    let on_message = Arc::new(bind::SendFunction(v8::Global::new(scope, on_message)));
    let on_exit = bind::SendFunction(v8::Global::new(scope, on_exit));
    let broker = rt::current();
    let grants = v8_grants_of(scope, &args);
    let id = LIVE.with(|l| l.borrow_mut().next_id());
    let handle = match (Spec { name, init, heap_mb, env, grants }).spawn(id, on_message, on_exit, broker.sender()) {
        Ok(handle) => handle,
        Err(e) => return bind::throw_error(scope, &e),
    };
    broker.keep_alive(true);
    LIVE.with(|l| l.borrow_mut().insert(id, handle));
    let obj = v8::Object::new(scope);
    let data: v8::Local<v8::Value> = v8::Integer::new_from_unsigned(scope, id).into();
    crate::methods!(scope, obj, data = data;
        "post" => post_to_web,
        "terminate" => terminate_web,
        "busyMs" => busy_ms,
        "cpuMs" => cpu_ms,
    );
    rv.set(obj.into());
}

fn with_handle<R>(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, f: impl FnOnce(&Handle) -> R) -> Option<R> {
    let id = args.data().uint32_value(scope)?;
    LIVE.with(|l| l.borrow().get(&id).map(f))
}

fn post_to_web(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let Some(bytes) = crate::host::host::serialize_value(scope, args.get(0)) else { return };
    with_handle(scope, &args, |h| {
        _ = h.tx.send(Msg::Task(Box::new(move |scope| {
            if let Some(function) = ON_MESSAGE.with(|m| m.borrow().clone()) {
                call_with(scope, &function, &bytes);
            }
        })));
    });
}

fn terminate_web(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    with_handle(scope, &args, |h| {
        h.killed.store(true, Ordering::SeqCst);
        h.stopping.store(true, Ordering::SeqCst);
        h.isolate.terminate_execution();
        _ = h.tx.send(Msg::Wake);
    });
}

fn busy_ms(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let ms = with_handle(scope, &args, |h| {
        let since = h.busy.load(Ordering::Relaxed);
        if since == 0 { 0 } else { rt::busy_stamp().saturating_sub(since).max(1) }
    })
    .unwrap_or(0);
    rv.set_double(ms as f64);
}

fn cpu_ms(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    rv.set_double(with_handle(scope, &args, Handle::cpu_ms).unwrap_or(0.0));
}

thread_local! {
    static HEAP_MB: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    static THREADS: std::cell::RefCell<Option<Arc<Threads>>> = const { std::cell::RefCell::new(None) };
}

pub fn heap_mb() -> Option<usize> {
    HEAP_MB.with(|h| h.get())
}

pub fn worker_threads() -> Option<Arc<Threads>> {
    THREADS.with(|t| t.borrow().clone())
}

pub(crate) struct HeapGuard {
    handle: v8::IsolateHandle,
    reason: Arc<Mutex<Option<String>>>,
    stopping: Arc<AtomicBool>,
}

impl HeapGuard {
    pub(crate) fn install(runtime: &mut rt::Runtime, handle: v8::IsolateHandle, reason: Arc<Mutex<Option<String>>>, stopping: Arc<AtomicBool>) -> Box<Self> {
        let guard = Box::new(Self { handle, reason, stopping });
        let data = &*guard as *const Self as *mut std::ffi::c_void;
        runtime.isolate.add_near_heap_limit_callback(Self::near_limit, data);
        guard
    }

    extern "C" fn near_limit(data: *mut std::ffi::c_void, current: usize, _initial: usize) -> usize {
        let guard = unsafe { &*(data as *const Self) };
        if let Ok(mut reason) = guard.reason.lock() {
            reason.get_or_insert_with(|| "memory".to_owned());
        }
        guard.stopping.store(true, Ordering::SeqCst);
        guard.handle.terminate_execution();
        current + current / 2
    }
}

pub(crate) enum Init {
    Page(Vec<u8>),
    Frame(String),
}

impl Init {
    fn value<'s>(&self, scope: &mut v8::PinScope<'s, '_>) -> Option<v8::Local<'s, v8::Value>> {
        match self {
            Init::Page(bytes) => crate::host::host::deserialize_bytes(scope, bytes),
            Init::Frame(text) => {
                let text = bind::string(scope, text);
                v8::json::parse(scope, text)
            }
        }
    }
}

fn install_natives<'s>(scope: &mut v8::PinScope<'s, '_>, natives: v8::Local<'s, v8::Object>, grants: Grants) {
    use crate::host::binding::v8::{add, install, set_values};
    add(scope, natives, "surface", crate::host::webnative::SURFACE);
    add(scope, natives, "dialog", crate::host::webnative::DIALOG);
    grants.install(scope, natives);
    add(scope, natives, "webgl", crate::host::webgl::WEBGL);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let gpu = add(scope, natives, "gpu", crate::host::webgpu::GPU);
        install(scope, gpu, crate::host::webgpu::CANVAS);
    }
    let audio = add(scope, natives, "audio", crate::host::audio::AUDIO);
    set_values(scope, audio, crate::host::audio::values());
    crate::host::worker::install(scope, natives);
    add(scope, natives, "codecs", crate::host::codecs::CODECS);
    add(scope, natives, "iframes", crate::host::iframe::IFRAMES);
}

pub(crate) fn run_page(runtime: &mut rt::Runtime, init: Init, env: &[(String, String)], grants: Grants, stopping: &Arc<AtomicBool>) -> i32 {
    let code = run_web(runtime, init, env, grants, stopping);
    clear_page();
    code
}

fn run_web(runtime: &mut rt::Runtime, init: Init, env: &[(String, String)], grants: Grants, stopping: &Arc<AtomicBool>) -> i32 {
    crate::host::modules::set_loader(std::rc::Rc::new(crate::host::dom::WebLoader));
    crate::host::webnative::watch_stopping(stopping.clone());
    let env = env.to_vec();
    runtime.task(move |scope| {
        let natives = v8::Object::new(scope);
        let host = crate::host::host::object(scope);
        bind::set(scope, natives, "host", host.into());
        let create = v8::Function::new(scope, crate::host::dom::create_document).unwrap();
        bind::set(scope, natives, "createDocument", create.into());
        install_natives(scope, natives, grants);
        let port = v8::Object::new(scope);
        crate::methods!(scope, port,
            "post" => post_to_broker,
            "onMessage" => set_on_message,
        );
        bind::set(scope, natives, "port", port.into());
        if let Some(init) = init.value(scope) {
            bind::set(scope, natives, "init", init);
        }
        let env: Vec<(&str, v8::Local<v8::Value>)> = env.iter().map(|(key, value)| (key.as_str(), bind::string(scope, value).into())).collect();
        let env = bind::object(scope, &env);
        bind::set(scope, natives, "env", env.into());
        match init {
            Init::Page(_) => {
                crate::host::world::install(scope, natives);
                let sys = crate::host::sys::object(scope, &[]);
                bind::set(scope, natives, "sys", sys.into());
                if let Some(own) = v8::Function::builder(own_env).data(env.into()).build(scope) {
                    bind::set(scope, sys, "env", own.into());
                }
            }
            Init::Frame(_) => crate::host::sys::adopt(rt::current().platform()),
        }
        crate::host::sys::boot_module(scope, crate::host::bundle::PAGE_URL, natives.into());
    });
    runtime.lp.keep_alive(true);
    runtime.run_until(|| stopping.load(Ordering::SeqCst))
}

fn own_env(_: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    rv.set(args.data());
}

fn post_to_broker(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let Some(bytes) = crate::host::host::serialize_value(scope, args.get(0)) else { return };
    let Some((broker, on_message)) = UPSTREAM.with(|u| u.borrow().clone()) else { return };
    _ = broker.send(Msg::Task(Box::new(move |scope| call_with(scope, &on_message.0, &bytes))));
}

fn set_on_message(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let Ok(function) = v8::Local::<v8::Function>::try_from(args.get(0)) else {
        return bind::throw_type_error(scope, "port.onMessage: not a function");
    };
    let function = v8::Global::new(scope, function);
    ON_MESSAGE.with(|m| *m.borrow_mut() = Some(function));
}
