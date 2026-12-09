use std::cell::RefCell;
#[cfg(target_os = "linux")]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::host::binding::{Args, Error, ErrorKind, Value};
use crate::host::capabilities::{self, hardware};

thread_local! {
    static SYSTEM: RefCell<System> = RefCell::new(System::default());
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
    pub(crate) dialogs: Arc<crate::host::webnative::Dialogs>,
    pub(crate) user: Arc<crate::host::activation::User>,
    pub(crate) claim: Option<u64>,
    pub(crate) backend: crate::host::backend::Config,
    pub(crate) storage: Option<crate::storage::Place>,
    pub(crate) seal: Option<Arc<str>>,
    pub(crate) fs: Option<crate::runtime::Workspace>,
    pub(crate) picker: crate::host::picker::Picker,
    pub(crate) capture: crate::host::capture::Allowed,
    pub(crate) idle: bool,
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

impl System {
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
        let idle = on("idleDetection");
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
        let system = self;
        let workspace = system.workspace.get_or_insert_with(crate::runtime::Workspace::new);
        let picker = crate::host::picker::Picker::new(app.as_deref().map(|app| workspace.scoped(Some(Vec::new()), Some(app))));
        let fs = fs.and_then(|fs| match fs {
            Ok(files) => app.as_deref().map(|app| workspace.files(files, app)),
            Err(roots) => Some(workspace.scoped(roots, app.as_deref())),
        });
        let storage = crate::host::storage::place(wanted);
        let seal = storage.as_ref().map(|place| Arc::from(place.key.as_str()));
        Grants {
            dialogs: Arc::default(),
            user: Arc::default(),
            claim: None,
            backend: Default::default(),
            storage,
            seal,
            #[cfg(target_os = "linux")]
            office: system.office.as_ref().filter(|_| office).map(|service| service.for_web(fs.clone())),
            fs,
            capture,
            idle,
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
    let apps = crate::host::origin::is_apps_window(init);
    let mut grants = SYSTEM.with(|s| s.borrow_mut().grants(if apps { wanted } else { &serde_json::Value::Null }));
    grants.backend = if apps { crate::host::backend::config_of(init) } else { crate::host::backend::Config::default() };
    grants.user = Arc::new(crate::host::activation::User::new(crate::host::activation::Realm::of(init)));
    grants.claim = init.get("token").and_then(serde_json::Value::as_str).and_then(|token| token.parse().ok());
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if apps && init["tier"]["system"] == true {
        grants.system = grants.system.map(|_| capabilities::system::Access::Change);
    }
    grants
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
        Ok(SYSTEM.with(|s| s.borrow().workspace.as_ref().is_some_and(|workspace| workspace.unlend(&owner, &name))).into())
    }
    "lendPaths" => fn lend_paths(args) {
        let owner = args.text(0).unwrap_or_default();
        lend_listed(&owner, args.given_json(1))
    }
}

fn with_workspace<T, E: Into<crate::runtime::FsError>>(work: impl FnOnce(&crate::runtime::Workspace) -> Result<T, E>) -> Result<T, crate::runtime::FsError> {
    SYSTEM.with(|s| work(s.borrow_mut().workspace.get_or_insert_with(crate::runtime::Workspace::new))).map_err(Into::into)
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
        _ => return None,
    };
    adopted.inspect_err(|error| log::warn!("{owner}: a lent {what} is refused: {}", error.message)).ok()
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

#[cfg(target_os = "linux")]
fn open_office() -> Result<(), String> {
    SYSTEM.with(|system| {
        let mut system = system.borrow_mut();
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
        let bluetooth = SYSTEM.with(|s| s.borrow().bluetooth.clone());
        match std::thread::Builder::new().name("acde-bluetooth".into()).spawn(move || bluetooth.restore()) {
            Ok(_) => Ok(Value::Undefined),
            Err(e) => Err(Error::new(ErrorKind::Error, format!("restoreBluetooth: {e}"))),
        }
    }
    "startDevices" => fn start_devices(args) {
        SYSTEM.with(|s| s.borrow().devices.start());
        Ok(Value::Undefined)
    }
    "watchRemovable" => fn watch_removable_native(args) {
        let Some(callback) = args.callback(0) else {
            return Err(Error::new(ErrorKind::Type, "watchRemovable(callback)"));
        };
        watch_removable(callback)
    }
    "closeOffice" => fn close_office(args) {
        if let Some(office) = SYSTEM.with(|s| s.borrow_mut().office.take()) {
            office.close();
        }
        Ok(Value::Undefined)
    }
}
