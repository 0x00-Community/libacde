use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::host::bind;
use crate::host::binding::{Args, Error, ErrorKind, Value};
use crate::host::capabilities::{self, hardware};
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

pub(crate) fn thread_cpu_ns(tid: i32) -> u64 {
    let stat = std::fs::read_to_string(format!("/proc/self/task/{tid}/schedstat")).unwrap_or_default();
    stat.split_whitespace().next().and_then(|ns| ns.parse::<u64>().ok()).unwrap_or(0)
}

pub(crate) fn current_tid() -> i32 {
    cfg_select! {
        target_os = "linux" => rustix::thread::gettid().as_raw_nonzero().get(),
        _ => 0,
    }
}

impl Handle {
    fn cpu_ms(&self) -> f64 {
        (thread_cpu_ns(self.tid) + self.threads.cpu_ns()) as f64 / 1e6
    }
}

#[derive(Default)]
pub struct Threads {
    live: Mutex<Vec<i32>>,
    ended_ns: AtomicU64,
}

impl Threads {
    pub fn enter(&self) -> i32 {
        let tid = current_tid();
        if let Ok(mut live) = self.live.lock() {
            live.push(tid);
        }
        tid
    }

    pub fn leave(&self, tid: i32) {
        self.ended_ns.fetch_add(thread_cpu_ns(tid), Ordering::Relaxed);
        if let Ok(mut live) = self.live.lock() {
            live.retain(|t| *t != tid);
        }
    }

    pub(crate) fn cpu_ns(&self) -> u64 {
        let live: u64 = self.live.lock().map(|live| live.iter().map(|tid| thread_cpu_ns(*tid)).sum()).unwrap_or(0);
        live + self.ended_ns.load(Ordering::Relaxed)
    }
}

#[derive(Default)]
struct Webs {
    live: bind::Slab<Handle>,
    system: System,
}

#[derive(Default)]
struct System {
    workspace: Option<crate::runtime::Workspace>,
    terminals: Option<std::sync::Arc<dyn crate::terminal::TerminalHost>>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    networks: crate::runtime::Networks,
    #[cfg(target_os = "linux")]
    bluetooth: crate::runtime::Bluetooths,
    #[cfg(target_os = "linux")]
    sounds: crate::runtime::Sounds,
    #[cfg(target_os = "linux")]
    devices: crate::runtime::Devices,
    #[cfg(target_os = "linux")]
    power: crate::runtime::Power,
    #[cfg(target_os = "linux")]
    office: Option<crate::runtime::OfficeService>,
}

pub(crate) struct Grants {
    pub(crate) app: Option<String>,
    pub(crate) backend: crate::host::backend::Config,
    pub(crate) storage: Option<crate::storage::Place>,
    pub(crate) fs: Option<crate::runtime::Workspace>,
    pub(crate) picker: crate::host::picker::Picker,
    pub(crate) capture: crate::host::capture::Allowed,
    pub(crate) terminal: Option<std::sync::Arc<dyn crate::terminal::TerminalHost>>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) network: Option<crate::runtime::Networks>,
    #[cfg(target_os = "linux")]
    pub(crate) office: Option<crate::runtime::OfficeService>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) system: Option<capabilities::system::Access>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) processes: Option<crate::runtime::Processes>,
    #[cfg(target_os = "linux")]
    pub(crate) bluetooth: Option<crate::runtime::Bluetooths>,
    #[cfg(target_os = "linux")]
    pub(crate) audio: Option<crate::runtime::Sounds>,
    #[cfg(target_os = "linux")]
    pub(crate) devices: Option<crate::runtime::Devices>,
    #[cfg(target_os = "linux")]
    pub(crate) power: Option<crate::runtime::Power>,
    pub(crate) input: Option<Option<Arc<dyn crate::host::Input>>>,
    pub(crate) display: Option<(Option<Arc<dyn crate::host::Display>>, hardware::display::Backlight)>,
}

impl Webs {
    #[cfg(target_os = "linux")]
    fn backlight(system: &System) -> hardware::display::Backlight {
        system.power.clone()
    }

    #[cfg(not(target_os = "linux"))]
    fn backlight(_: &System) -> hardware::display::Backlight {
        hardware::display::Backlight
    }

    fn grants(&mut self, wanted: &serde_json::Value) -> Grants {
        let on = |name: &str| wanted.get(name).and_then(serde_json::Value::as_bool) == Some(true);
        let strings = |value: &serde_json::Value| -> Option<Vec<String>> { value.as_array()?.iter().map(|v| v.as_str().map(str::to_owned)).collect() };
        let fs = match wanted.get("fs") {
            Some(serde_json::Value::Bool(true)) => Some(Err(None)),
            Some(v @ serde_json::Value::Array(_)) => Some(Err(Some(strings(v).unwrap_or_default()))),
            Some(files @ serde_json::Value::Object(_)) => {
                let places = files.get("places").and_then(strings).unwrap_or_default();
                Some(Ok(crate::runtime::Files::new(&places, files.get("paths").and_then(serde_json::Value::as_bool) == Some(true))))
            }
            _ => None,
        };
        let app = wanted.get("app").and_then(serde_json::Value::as_str).map(str::to_owned);
        let capture = crate::host::capture::Allowed { camera: on("camera"), microphone: on("microphone") };
        let terminal = on("terminal");
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let network = on("network");
        #[cfg(target_os = "linux")]
        let office = on("office");
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let computer = on("system").then_some(capabilities::system::Access::Read);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let processes = match wanted.get("processes") {
            Some(serde_json::Value::Bool(true)) => Some(false),
            Some(grant @ serde_json::Value::Object(_)) => Some(grant.get("signal").and_then(serde_json::Value::as_bool) == Some(true)),
            _ => None,
        }
        .map(crate::runtime::Processes::new);
        #[cfg(target_os = "linux")]
        let bluetooth = on("bluetooth");
        #[cfg(target_os = "linux")]
        let audio = on("audio");
        #[cfg(target_os = "linux")]
        let devices = on("devices");
        #[cfg(target_os = "linux")]
        let power = on("power");
        let input = on("input");
        let display = on("display");
        let system = &mut self.system;
        let workspace = system.workspace.get_or_insert_with(crate::runtime::Workspace::new);
        let picker = crate::host::picker::Picker::new(app.as_deref().map(|app| workspace.scoped(Some(Vec::new()), Some(app))));
        let fs = fs.and_then(|fs| match fs {
            Ok(files) => app.as_deref().map(|app| workspace.files(files, app)),
            Err(roots) => Some(workspace.scoped(roots, app.as_deref())),
        });
        Grants {
            backend: Default::default(),
            storage: crate::host::storage::place(wanted),
            #[cfg(target_os = "linux")]
            office: system.office.as_ref().filter(|_| office).map(|service| service.for_web(fs.clone())),
            fs,
            capture,
            app,
            picker,
            terminal: terminal.then(|| system.terminals.get_or_insert_with(crate::terminal::host).clone()),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            network: network.then(|| system.networks.clone()),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            system: computer,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            processes,
            #[cfg(target_os = "linux")]
            bluetooth: bluetooth.then(|| system.bluetooth.clone()),
            #[cfg(target_os = "linux")]
            audio: audio.then(|| system.sounds.clone()),
            #[cfg(target_os = "linux")]
            devices: devices.then(|| system.devices.clone()),
            #[cfg(target_os = "linux")]
            power: power.then(|| system.power.clone()),
            input: input.then(|| crate::host::sys::platform().ok().and_then(|platform| platform.input())),
            display: display.then(|| (crate::host::sys::platform().ok().and_then(|platform| platform.display()), Self::backlight(system))),
        }
    }
}

pub(crate) fn grants_of(init: &serde_json::Value, wanted: &serde_json::Value) -> Grants {
    let mut grants = WEBS.with(|w| w.borrow_mut().grants(wanted));
    grants.backend = crate::host::backend::config_of(init);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if init["tier"]["system"] == true {
        grants.system = grants.system.map(|_| capabilities::system::Access::Change);
    }
    grants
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

#[cfg(unix)]
#[derive(serde::Deserialize)]
struct Lent {
    name: String,
    #[serde(default)]
    label: String,
    kind: String,
    #[serde(default)]
    writable: bool,
    fd: usize,
}

#[cfg(unix)]
fn handed(given: Option<serde_json::Value>) -> Vec<Option<std::os::fd::OwnedFd>> {
    let tokens: Vec<String> = given.and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default();
    crate::runtime::fs::claim_handed(&tokens)
}

pub(crate) fn lend(owner: &str, root: crate::runtime::LentRoot) -> Result<String, crate::runtime::FsError> {
    with_workspace(|workspace| workspace.lend(owner, root))
}

pub(crate) fn lend_file(owner: &str, file: crate::runtime::LentFile) -> Result<String, crate::runtime::FsError> {
    with_workspace(|workspace| workspace.lend_file(owner, file))
}

pub(crate) fn lent_file(owner: &str, name: &str) -> Option<crate::runtime::LentFile> {
    WEBS.with(|w| w.borrow().system.workspace.as_ref().and_then(|workspace| workspace.lent_file_of(owner, name)))
}

pub(crate) fn place_dir(name: &str) -> Option<String> {
    WEBS.with(|w| w.borrow_mut().system.workspace.get_or_insert_with(crate::runtime::Workspace::new).place_dir(name))
}

fn lend_listed(owner: &str, paths: Option<serde_json::Value>) -> Result<Value, Error> {
    let paths: Vec<String> = paths.and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default();
    let lent: Result<Vec<_>, _> = paths.iter().map(|path| with_workspace(|workspace| workspace.lend_path(owner, path, true))).collect();
    let lent = lent.map_err(|error| Error::new(ErrorKind::Error, error.message))?;
    let entry = |crate::runtime::Dropped { name, label, kind, writable }| {
        Value::Object(vec![("name", name.into()), ("label", label.into()), ("kind", kind.as_str().into()), ("writable", writable.into())])
    };
    Ok(Value::Array(lent.into_iter().flatten().map(entry).collect()))
}

fn lossy(args: &mut dyn Args, i: usize) -> String {
    if args.is_undefined(i) { "undefined".to_owned() } else { args.string(i) }
}

crate::host::binding::natives! { pub(crate) LEND:
    "unlendRoot" => fn unlend_root(args) {
        let (owner, name) = (lossy(args, 0), lossy(args, 1));
        Ok(WEBS.with(|w| w.borrow().system.workspace.as_ref().is_some_and(|workspace| workspace.unlend(&owner, &name))).into())
    }
    "lendPaths" => fn lend_paths(args) {
        let owner = args.text(0).unwrap_or_default();
        lend_listed(&owner, args.given_json(1))
    }
}

fn with_workspace<T, E: Into<crate::runtime::FsError>>(work: impl FnOnce(&crate::runtime::Workspace) -> Result<T, E>) -> Result<T, crate::runtime::FsError> {
    WEBS.with(|w| work(w.borrow_mut().system.workspace.get_or_insert_with(crate::runtime::Workspace::new))).map_err(Into::into)
}

#[cfg(unix)]
enum Adopted {
    Folder(String),
    File(String),
}

#[cfg(unix)]
fn adopt(owner: &str, lent: Lent, fds: &mut [Option<std::os::fd::OwnedFd>]) -> Option<Adopted> {
    use crate::runtime::{LentFile, LentRoot};
    let fd = fds.get_mut(lent.fd).and_then(Option::take)?;
    let (what, adopted) = match lent.kind.as_str() {
        "directory" => ("folder", lend(owner, LentRoot::from_fd(lent.name, lent.label, lent.writable, fd)).map(Adopted::Folder)),
        "file" => ("file", lend_file(owner, LentFile::from_fd(lent.name, lent.label, lent.writable, fd)).map(Adopted::File)),
        "draft" | "reopened" => ("file", restage(owner, &lent.name, lent.kind == "draft", std::fs::File::from(fd)).map(Adopted::File)),
        _ => return None,
    };
    adopted.inspect_err(|error| log::warn!("{owner}: a lent {what} is refused: {}", error.message)).ok()
}

#[cfg(unix)]
fn restage(owner: &str, name: &str, draft: bool, file: std::fs::File) -> Result<String, crate::runtime::FsError> {
    let Some(lent) = lent_file(owner, name) else {
        return Err(crate::runtime::FsError { status: 404, code: "ENOENT", message: format!("no file {name} is lent to {owner}") });
    };
    if draft {
        lent.stage(file)
    } else {
        lent.reopened(file)
    }
    Ok(name.to_owned())
}

#[cfg(unix)]
crate::host::binding::natives! { pub(crate) ADOPT:
    "adoptLent" => fn adopt_lent(args) {
        let owner = args.text(0).unwrap_or_default();
        let (lent, mut fds) = (args.given_json(1), handed(args.given_json(2)));
        let lent: Vec<Lent> = lent.and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default();
        let (mut folders, mut files) = (Vec::new(), Vec::new());
        for adopted in lent.into_iter().filter_map(|lent| adopt(&owner, lent, &mut fds)) {
            match adopted {
                Adopted::Folder(name) => folders.push(name),
                Adopted::File(name) => files.push(name),
            }
        }
        Ok(Value::Object(vec![("folders", folders.into()), ("files", files.into())]))
    }
}

impl Grants {
    fn install(self, scope: &mut v8::PinScope, natives: v8::Local<v8::Object>) {
        crate::host::capture::install(scope, natives, self.capture, self.app.as_deref());
        crate::host::device::install(scope, natives);
        crate::host::webnative::adopt(self.app, crate::host::rt::current().platform());
        crate::host::backend::install_config(scope, natives, self.backend);
        if let Some(place) = self.storage {
            let cache = place.dir.as_ref().and_then(|_| crate::host::code_cache::Store::for_partition(&place.key));
            crate::host::code_cache::use_store(cache);
            crate::host::storage::install(scope, natives, place);
        }
        if let Some(fs) = self.fs {
            capabilities::fs::install(scope, natives, fs);
        }
        crate::host::picker::install(scope, natives, self.picker);
        if let Some(terminals) = self.terminal {
            capabilities::terminal::install(scope, natives, terminals);
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(networks) = self.network {
            capabilities::network::install(scope, natives, networks);
        }
        #[cfg(target_os = "linux")]
        if let Some(office) = self.office {
            capabilities::office::install(scope, natives, office);
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(access) = self.system {
            capabilities::system::install(scope, natives, access);
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(processes) = self.processes {
            capabilities::processes::install(scope, natives, processes);
        }
        #[cfg(target_os = "linux")]
        if let Some(bluetooth) = self.bluetooth {
            hardware::bluetooth::install(scope, natives, bluetooth);
        }
        #[cfg(target_os = "linux")]
        if let Some(sounds) = self.audio {
            hardware::sound::install(scope, natives, sounds);
        }
        #[cfg(target_os = "linux")]
        if let Some(devices) = self.devices {
            hardware::devices::install(scope, natives, devices);
        }
        #[cfg(target_os = "linux")]
        if let Some(power) = self.power {
            hardware::power::install(scope, natives, power);
        }
        if let Some(input) = self.input {
            hardware::input::install(scope, natives, input);
        }
        if let Some((display, power)) = self.display {
            hardware::display::install(scope, natives, display, power);
        }
    }
}

thread_local! {
    static WEBS: RefCell<Webs> = RefCell::new(Webs::default());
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
                    WEBS.with(|w| w.borrow_mut().live.remove(&id));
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
    hardware::bluetooth::clear();
    #[cfg(target_os = "linux")]
    hardware::sound::clear();
    #[cfg(target_os = "linux")]
    hardware::devices::clear();
    #[cfg(target_os = "linux")]
    hardware::power::clear();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    capabilities::processes::clear();
    hardware::input::clear();
    hardware::display::clear();
    bind::clear_promises();
}

#[cfg(target_os = "linux")]
fn open_office() -> Result<(), String> {
    WEBS.with(|w| {
        let mut w = w.borrow_mut();
        let system = &mut w.system;
        if system.office.is_some() {
            return Ok(());
        }
        let workspace = system.workspace.get_or_insert_with(crate::runtime::Workspace::new).scoped(None, None);
        system.office = Some(crate::runtime::OfficeService::open(&workspace)?);
        Ok(())
    })
}

#[cfg(target_os = "linux")]
fn watch_removable(callback: crate::host::binding::Callback) -> Result<Value, Error> {
    static WATCHING: AtomicBool = AtomicBool::new(false);
    if WATCHING.swap(true, Ordering::AcqRel) {
        return Ok(Value::Undefined);
    }
    match crate::runtime::fs::removable::watch(move |ids: Vec<String>| _ = callback.call(vec![ids.into()])) {
        Ok(ids) => Ok(ids.into()),
        Err(error) => {
            WATCHING.store(false, Ordering::Release);
            Err(Error::new(ErrorKind::Error, format!("watchRemovable: {error}")))
        }
    }
}

#[cfg(target_os = "linux")]
crate::host::binding::natives! { pub(crate) SESSION:
    "openOffice" => fn open_office_native(args) {
        Ok(match open_office() {
            Ok(()) => Value::Null,
            Err(message) => message.into(),
        })
    }
    "restoreBluetooth" => fn restore_bluetooth(args) {
        let bluetooth = WEBS.with(|w| w.borrow().system.bluetooth.clone());
        match std::thread::Builder::new().name("acde-bluetooth".into()).spawn(move || bluetooth.restore()) {
            Ok(_) => Ok(Value::Undefined),
            Err(e) => Err(Error::new(ErrorKind::Error, format!("restoreBluetooth: {e}"))),
        }
    }
    "startDevices" => fn start_devices(args) {
        WEBS.with(|w| w.borrow().system.devices.start());
        Ok(Value::Undefined)
    }
    "watchRemovable" => fn watch_removable_native(args) {
        let Some(callback) = args.callback(0) else {
            return Err(Error::new(ErrorKind::Type, "watchRemovable(callback)"));
        };
        watch_removable(callback)
    }
    "closeOffice" => fn close_office(args) {
        if let Some(office) = WEBS.with(|w| w.borrow_mut().system.office.take()) {
            office.close();
        }
        Ok(Value::Undefined)
    }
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
    let id = WEBS.with(|w| w.borrow_mut().live.next_id());
    let handle = match (Spec { name, init, heap_mb, env, grants }).spawn(id, on_message, on_exit, broker.sender()) {
        Ok(handle) => handle,
        Err(e) => return bind::throw_error(scope, &e),
    };
    broker.keep_alive(true);
    WEBS.with(|w| w.borrow_mut().live.insert(id, handle));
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
    WEBS.with(|w| w.borrow().live.get(&id).map(f))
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
        crate::host::webnative::install(scope, natives);
        grants.install(scope, natives);
        crate::host::webgl::install(scope, natives);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        crate::host::webgpu::install(scope, natives);
        crate::host::audio::install(scope, natives);
        crate::host::worker::install(scope, natives);
        crate::host::codecs::install(scope, natives);
        let iframes = v8::Object::new(scope);
        crate::host::binding::v8::install(scope, iframes, crate::host::iframe::IFRAMES);
        bind::set(scope, natives, "iframes", iframes.into());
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
        crate::host::binding::v8::set_values(scope, natives, vec![("settings", crate::host::sys::settings_value())]);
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
