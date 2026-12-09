use std::cell::RefCell;
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use cap_std::fs::Dir;
use j8::frame::{Error as JsError, IsolateHandle, JsObject, ModuleLoad, ModuleLookup, Platform, Pool, Scope, ScriptKind, Source, Task, Value as JsValue};
use j8::platform::DefaultPlatform;
use serde::Deserialize;

use crate::host::{
    binding::{Callback, Error, ErrorKind, Hold, Input, Later, Value},
    bundle,
    j8web::{self, dom, natives, tasks},
    modules,
};
use crate::runtime::time_zone::LocalZone;
use crate::runtime::{Chunks, Upload};
use futures_util::StreamExt;

const PREFIX: &str = "app-backend:";
const SCHEME: &str = "acde-app-backend";
const INLINE: usize = 1 << 20;
const MAX_FILE: usize = 272 * 1024 * 1024;
const PATIENCE: Patience = Patience { notice: Duration::from_secs(10), limit: Duration::from_secs(300) };

#[derive(Clone, Copy)]
struct Patience {
    notice: Duration,
    limit: Duration,
}

pub(crate) fn is_route(route: &str) -> bool {
    route.strip_prefix(PREFIX).is_some_and(|id| id.parse::<u32>().is_ok())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

fn error(message: impl ToString) -> Error {
    Error::new(ErrorKind::Error, message.to_string())
}

fn relative(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|part| matches!(part, Component::Normal(_)))
}

#[derive(Deserialize)]
struct Options {
    route: String,
    app: String,
    root: PathBuf,
    entry: String,
    dirs: Vec<PathBuf>,
    data: PathBuf,
    port: u16,
    env: HashMap<String, String>,
}

pub(super) fn under(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let actual = path.canonicalize().map_err(|err| format!("{}: {err}", path.display()))?;
    if !actual.starts_with(root) {
        return Err(format!("{} is outside the application package", path.display()));
    }
    Ok(actual)
}

struct Loader {
    prefix: String,
    dirs: Vec<(PathBuf, Dir)>,
}

impl Loader {
    fn module(&self, url: &url::Url) -> Result<PathBuf, String> {
        if url.scheme() != SCHEME || url.has_authority() || url.query().is_some() || url.fragment().is_some() {
            return Err(format!("{url}: only modules in the backend assets may be loaded"));
        }
        let relative_url = url.path().strip_prefix(&self.prefix).ok_or_else(|| format!("{url}: outside the backend assets"))?;
        let decoded = percent_encoding::percent_decode_str(relative_url).decode_utf8().map_err(|_| format!("{url}: invalid module path"))?;
        if decoded.contains('\\') || decoded.contains('\0') || decoded.split('/').any(|part| part.is_empty() || matches!(part, "." | "..")) {
            return Err(format!("{url}: invalid module path"));
        }
        let file = PathBuf::from(&*decoded);
        if !relative(&file) || !matches!(file.extension().and_then(|ext| ext.to_str()), Some("js" | "mjs")) {
            return Err(format!("{url}: a backend module must be packaged as JavaScript"));
        }
        Ok(file)
    }
}

impl modules::Loader for Loader {
    fn resolve(&self, specifier: &str, referrer: &str) -> Result<String, String> {
        if !modules::url_like(specifier) {
            let base = url::Url::parse(referrer).map_err(|err| err.to_string())?;
            let from = self.module(&base)?;
            let parts = specifier.splitn(if specifier.starts_with('@') { 3 } else { 2 }, '/').collect::<Vec<_>>();
            let (name, subpath) = if specifier.starts_with('@') && parts.len() >= 2 {
                (format!("{}/{}", parts[0], parts[1]), parts.get(2).copied().unwrap_or(""))
            } else {
                (parts[0].to_owned(), parts.get(1).copied().unwrap_or(""))
            };
            if name.is_empty()
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"@/-_.".contains(&b))
                || !subpath.is_empty() && !relative(Path::new(subpath))
            {
                return Err(format!("invalid backend package specifier {specifier}"));
            }
            let (dir, _) = self.dirs.iter().find(|(_, dir)| dir.is_file(&from)).ok_or_else(|| format!("unknown backend module {referrer}"))?;
            let pkg = crate::host::package_graph::scoped_package(dir, &dir.join(from), &name)?;
            under(&pkg, &pkg.join("package.json"))?;
            let file = crate::host::sys::FileLoader::package_entry(&pkg, &name, subpath)?;
            let file = under(&pkg, &file)?;
            let relative = file.strip_prefix(dir).map_err(|err| err.to_string())?;
            let resource = relative
                .iter()
                .map(|part| percent_encoding::utf8_percent_encode(&part.to_string_lossy(), percent_encoding::NON_ALPHANUMERIC).to_string())
                .collect::<Vec<_>>()
                .join("/");
            return Ok(format!("{SCHEME}:{}{resource}", self.prefix));
        }
        let base = url::Url::parse(referrer).map_err(|err| err.to_string())?;
        let target = base.join(specifier).map_err(|err| err.to_string())?;
        self.module(&target)?;
        Ok(target.into())
    }

    fn load(&self, specifier: &str) -> Result<String, String> {
        if specifier == bundle::APP_BACKEND_URL {
            return bundle::source(specifier).map(|source| source.into_owned()).ok_or_else(|| "backend bootstrap unavailable".into());
        }
        let url = url::Url::parse(specifier).map_err(|err| err.to_string())?;
        let file = self.module(&url)?;
        for (_, dir) in &self.dirs {
            match dir.read_to_string(&file) {
                Ok(source) => return Ok(source),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(format!("{url}: {err}")),
            }
        }
        Err(format!("{url}: module not found"))
    }
}

pub(crate) enum Event {
    Head { status: u16, headers: Vec<(String, String)> },
    Chunk(Vec<u8>),
    End,
}

pub(crate) struct Incoming {
    events: async_channel::Receiver<Event>,
    request: Option<RequestGuard>,
}

impl Incoming {
    pub async fn next(&self) -> Result<Event, String> {
        self.events.recv().await.map_err(|_| match self.request.as_ref().and_then(|RequestGuard(endpoint, _)| endpoint.ended.get()) {
            Some(reason) => format!("the application backend {reason}"),
            None => "the application backend failed (its log has the error)".to_owned(),
        })
    }

    fn refused(status: u16) -> Self {
        let (send, events) = async_channel::bounded(2);
        _ = send.try_send(Event::Head { status, headers: Vec::new() });
        _ = send.try_send(Event::End);
        Self { events, request: None }
    }
}

struct Signal(Mutex<(async_channel::Sender<()>, async_channel::Receiver<()>)>);

impl Signal {
    fn new() -> Self {
        Self(Mutex::new(async_channel::bounded(1)))
    }

    fn listen(&self) -> async_channel::Receiver<()> {
        lock(&self.0).1.clone()
    }

    fn wake(&self) {
        *lock(&self.0) = async_channel::bounded(1);
    }
}

#[derive(Default)]
struct Current {
    endpoint: Option<Arc<Endpoint>>,
    ended: Option<String>,
    released: bool,
}

struct Route {
    state: Mutex<Current>,
    changed: Signal,
}

impl Route {
    fn find(route: &str) -> Option<Arc<Self>> {
        lock(&ROUTES).get(route).cloned()
    }

    fn running(route: &str) -> Option<Arc<Endpoint>> {
        Self::find(route).and_then(|found| lock(&found.state).endpoint.clone())
    }

    fn left(&self, endpoint: &Arc<Endpoint>) {
        {
            let mut state = lock(&self.state);
            if state.endpoint.as_ref().is_some_and(|current| Arc::ptr_eq(current, endpoint)) {
                state.endpoint = None;
            }
            state.ended = endpoint.ended.get().cloned();
        }
        self.changed.wake();
    }

    fn release(&self) {
        let endpoint = {
            let mut state = lock(&self.state);
            state.released = true;
            state.endpoint.clone()
        };
        if let Some(endpoint) = endpoint {
            endpoint.stop();
        }
        self.changed.wake();
    }

    fn gone(state: &Current) -> String {
        match &state.ended {
            Some(reason) => format!("the application backend {reason} and is not started again"),
            None => "the application backend is not running".into(),
        }
    }

    async fn ready(&self, port: u16, patience: Patience) -> Result<(Arc<Endpoint>, Callback), String> {
        let began = Instant::now();
        let mut noticed = false;
        loop {
            let changed = self.changed.listen();
            let starting = {
                let state = lock(&self.state);
                if state.released {
                    return Err(Self::gone(&state));
                }
                match state.endpoint.as_ref().filter(|endpoint| !endpoint.stopping.load(Ordering::Acquire)) {
                    Some(endpoint) if endpoint.port != port => return Err(format!("the application backend does not serve port {port}")),
                    Some(endpoint) => match lock(&endpoint.handler).clone() {
                        Some(handler) if handler.alive() => return Ok((endpoint.clone(), handler)),
                        _ => Some(endpoint.app.clone()),
                    },
                    None => None,
                }
            };
            let waited = began.elapsed();
            if waited >= patience.limit {
                return Err(format!("the application backend did not become ready in {} s", patience.limit.as_secs()));
            }
            let until = if noticed { patience.limit } else { patience.notice.min(patience.limit) };
            let woke = futures_lite::future::or(
                async {
                    _ = changed.recv().await;
                    true
                },
                async {
                    ntex::time::sleep(until.saturating_sub(waited)).await;
                    false
                },
            )
            .await;
            if !woke && !noticed && began.elapsed() >= patience.notice {
                noticed = true;
                if let Some(app) = starting {
                    log::warn!(
                        "the backend of {app} is not ready after {} s; its requests wait up to {} s",
                        patience.notice.as_secs(),
                        patience.limit.as_secs()
                    );
                }
            }
        }
    }
}

struct Endpoint {
    app: String,
    route: Arc<Route>,
    ended: OnceLock<String>,
    port: u16,
    stopping: AtomicBool,
    isolate: Mutex<Option<IsolateHandle>>,
    close: Mutex<Option<Box<dyn Fn() + Send>>>,
    handler: Mutex<Option<Callback>>,
    shutdown: Mutex<Option<Callback>>,
    cancel: Mutex<Option<Callback>>,
    on_call: Callback,
    on_answer: Mutex<Option<Callback>>,
    next: AtomicU32,
    pending: Mutex<HashMap<u32, async_channel::Sender<Event>>>,
    bodies: Mutex<HashMap<u32, Chunks>>,
}

static ROUTES: LazyLock<Mutex<HashMap<String, Arc<Route>>>> = LazyLock::new(Mutex::default);

thread_local! {
    static INSIDE: RefCell<Option<(Arc<Endpoint>, Details)>> = const { RefCell::new(None) };
}

struct Details {
    dirs: Vec<PathBuf>,
    data: PathBuf,
    prefix: String,
}

impl Endpoint {
    fn stop(self: &Arc<Self>) {
        if self.stopping.swap(true, Ordering::AcqRel) {
            return;
        }
        _ = self.ended.set("was stopped".into());
        lock(&self.pending).clear();
        self.route.changed.wake();
        if lock(&self.shutdown).as_ref().is_some_and(|shutdown| shutdown.call(vec![])) {
            let endpoint = Arc::downgrade(self);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(3));
                if let Some(endpoint) = endpoint.upgrade() {
                    endpoint.terminate();
                }
            });
        } else {
            self.terminate();
        }
    }

    fn terminate(&self) {
        if let Some(isolate) = lock(&self.isolate).as_ref() {
            isolate.terminate();
        }
        if let Some(close) = lock(&self.close).as_ref() {
            close();
        }
    }
}

struct RequestGuard(Arc<Endpoint>, u32);

impl Drop for RequestGuard {
    fn drop(&mut self) {
        lock(&self.0.bodies).remove(&self.1);
        if lock(&self.0.pending).remove(&self.1).is_some()
            && let Some(cancel) = lock(&self.0.cancel).as_ref()
        {
            cancel.call(vec![self.1.into()]);
        }
    }
}

pub(crate) async fn request(
    route: &str,
    port: u16,
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Option<Upload>,
) -> Result<Incoming, String> {
    respond(route, port, method, path, headers, body, PATIENCE).await
}

async fn respond(
    route: &str,
    port: u16,
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Option<Upload>,
    patience: Patience,
) -> Result<Incoming, String> {
    let found = Route::find(route).ok_or_else(|| "the application backend is not running".to_owned())?;
    let (endpoint, handler, id, events) = loop {
        let (endpoint, handler) = found.ready(port, patience).await?;
        let id = endpoint.next.fetch_add(1, Ordering::Relaxed);
        let (send, events) = async_channel::bounded(1);
        let mut pending = lock(&endpoint.pending);
        if endpoint.stopping.load(Ordering::Acquire) {
            continue;
        }
        if pending.len() >= 32 {
            return Ok(Incoming::refused(503));
        }
        pending.insert(id, send);
        drop(pending);
        break (endpoint, handler, id, events);
    };
    let body = match body {
        None => Value::Null,
        Some(Upload::Bytes(bytes)) if bytes.len() <= INLINE => Value::from(bytes.to_vec()),
        Some(upload) => {
            let size = upload.size().map_or(-1.0, |size| size as f64);
            lock(&endpoint.bodies).insert(id, upload.chunks(INLINE));
            Value::Number(size)
        }
    };
    let guard = RequestGuard(endpoint, id);
    let headers = headers.into_iter().map(|(key, value)| Value::from(vec![key, value])).collect();
    if !handler.call(vec![id.into(), method.into(), path.into(), Value::Array(headers), body]) {
        return Err("the application backend stopped before it took the request".into());
    }
    Ok(Incoming { events, request: Some(guard) })
}

j8::runtime! {
    BackendRuntime {
        natives: [natives::HostNatives, tasks::TaskNatives],
    }
}

struct BackendPlatform {
    clock: DefaultPlatform,
    loader: Loader,
    zone: LocalZone,
}

impl Pool for BackendPlatform {
    fn threads(&self) -> usize {
        self.clock.threads()
    }

    fn run(&self, jobs: Vec<Task<'_>>) {
        self.clock.run(jobs);
    }
}

impl Platform for BackendPlatform {
    fn now(&self) -> Duration {
        self.clock.now()
    }
    fn wall_clock(&self) -> Duration {
        self.clock.wall_clock()
    }
    fn time_zone(&self) -> Option<String> {
        Some(self.zone.get())
    }

    fn load_module(&self, a: &mut Scope<'_, '_>, referrer: &str, specifier: &str) -> Result<(String, String), JsError> {
        use modules::Loader as _;
        self.loader
            .resolve(specifier, referrer)
            .and_then(|url| self.loader.load(&url).map(|source| (url, source)))
            .map_err(|message| a.throw(j8::frame::ErrorKind::Type, &message))
    }

    fn load_module_with_cache(&self, a: &mut Scope<'_, '_>, referrer: &str, specifier: &str, _cached: &ModuleLookup<'_>) -> Result<ModuleLoad, JsError> {
        if specifier.starts_with("acde:") {
            return j8web::modules::given_exports(a, specifier);
        }
        self.load_module(a, referrer, specifier).map(ModuleLoad::from)
    }

    fn host_module<'scope>(&self, a: &mut Scope<'scope, '_>, path: &str, name: &str) -> Result<JsValue<'scope>, JsError> {
        j8web::modules::given_export(a, path, name)
    }

    fn print(&self, line: &str) {
        log::info!(target: "js", "{line}");
    }

    fn unhandled_rejection<'scope>(&self, a: &mut Scope<'scope, '_>, promise: JsObject<'scope>, reason: JsValue<'scope>) {
        tasks::rejected(a, promise, reason);
    }
}

fn run(options: Options, loader: Loader, details: Details, endpoint: Arc<Endpoint>, on_exit: Callback, hold: Hold) {
    let platform = BackendRuntime::platform(BackendPlatform { clock: DefaultPlatform::default(), loader, zone: LocalZone::new() });
    let mut code = 0;
    let memory = Arc::new(AtomicBool::new(false));
    if !endpoint.stopping.load(Ordering::Acquire) {
        let info = serde_json::json!({
            "id": options.app, "entry": format!("{SCHEME}:{}", options.entry), "port": options.port,
            "packageRoot": options.root, "dataDir": options.data, "env": options.env,
            "os": if cfg!(target_os = "macos") { "darwin" } else if cfg!(windows) { "win32" } else { std::env::consts::OS },
            "arch": match std::env::consts::ARCH { "aarch64" => "arm64", "x86_64" => "x64", other => other },
            "pid": std::process::id(),
        });
        let own = Arc::clone(&endpoint);
        let seal: Arc<str> = Arc::from(format!("backend:{}", options.app));
        code = j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
            let js = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            *lock(&endpoint.isolate) = Some(js.handle());
            let exhausted = Arc::clone(&memory);
            let on_limit = Arc::clone(&endpoint);
            js.set_heap_limit(
                NonZeroUsize::new(384 << 20),
                Some(Box::new(move |current, _| {
                    exhausted.store(true, Ordering::Release);
                    on_limit.terminate();
                    current
                })),
            );
            let ready = js.enter(|a| {
                <BackendRuntime as j8::Host>::install(a);
                INSIDE.with(|slot| *slot.borrow_mut() = Some((own.clone(), details)));
                *lock(&own.close) = Some(Box::new(tasks::closer()));
                let ended = Arc::clone(&own);
                crate::host::crypto::adopt(Some(seal), Some(Arc::new(move || ended.stopping.load(Ordering::Acquire))));
                natives::install_tables(a);
                let natives = j8::Glue::natives(a);
                let backend = a.object();
                for table in [REALM, worker::WORKER, files::FILES] {
                    dom::install(a, backend, table)?;
                }
                dom::set_values(a, backend, vec![("info", Value::Json(info))])?;
                a.set_named(natives.into(), "applicationBackend", backend.into())?;
                j8web::seal(a)
            });
            if endpoint.stopping.load(Ordering::Acquire) {
                endpoint.terminate();
            }
            let source = bundle::source(bundle::APP_BACKEND_URL).expect("application backend bundle");
            let outcome = ready.and_then(|()| js.eval(&Source { text: &source, file: bundle::APP_BACKEND_URL }, ScriptKind::Entry)).and_then(|_| js.run());
            js.enter(|a| {
                worker::stop_all();
                INSIDE.with(|slot| slot.borrow_mut().take());
                crate::host::crypto::clear();
                j8web::modules::clear_given();
                let code = tasks::exit_code();
                tasks::clear();
                match outcome {
                    _ if memory.load(Ordering::Acquire) => 137,
                    Ok(()) | Err(JsError::Terminated) => code.unwrap_or(0),
                    Err(error) => {
                        let thrown = a.take_exception();
                        let stack = a.stack_text(thrown).map(|text| String::from(&**text)).unwrap_or_default();
                        log::error!("application backend: {error}: {stack}");
                        1
                    }
                }
            })
        });
    }
    lock(&endpoint.isolate).take();
    lock(&endpoint.close).take();
    endpoint.stopping.store(true, Ordering::Release);
    _ = endpoint.ended.set(if memory.load(Ordering::Acquire) { format!("ran out of memory (exit code {code})") } else { format!("exited with code {code}") });
    lock(&endpoint.pending).clear();
    endpoint.route.left(&endpoint);
    on_exit.call_then(vec![code.into(), Value::Null], move || drop(hold));
}

fn inside<T>(f: impl FnOnce(&Arc<Endpoint>, &Details) -> Result<T, Error>) -> Result<T, Error> {
    INSIDE.with(|slot| {
        let slot = slot.borrow();
        let (endpoint, details) = slot.as_ref().ok_or_else(|| error("not in an application backend"))?;
        f(endpoint, details)
    })
}

fn parsed_pairs(input: Input) -> Result<Vec<(String, String)>, Error> {
    let Input::Array(pairs) = input else { return Err(error("expected headers")) };
    pairs
        .into_iter()
        .map(|pair| match pair.items() {
            [Input::String(name), Input::String(value)] => Ok((name.clone(), value.clone())),
            _ => Err(error("invalid header")),
        })
        .collect()
}

fn send_response(id: u32, event: Event, last: bool) -> Result<Value, Error> {
    inside(|endpoint, _| {
        let mut pending = lock(&endpoint.pending);
        let sender = if last { pending.remove(&id) } else { pending.get(&id).cloned() };
        Ok(Value::Later(Later::new("acde-backend-response", move || Ok(sender.is_some_and(|sender| sender.send_blocking(event).is_ok()).into()))))
    })
}

crate::host::binding::natives! { REALM:
    "ready" => fn ready(args) {
        let handler = args.callback(0).ok_or_else(|| error("missing fetch handler"))?;
        let shutdown = args.callback(1).ok_or_else(|| error("missing shutdown handler"))?;
        let cancel = args.callback(2).ok_or_else(|| error("missing request cancellation handler"))?;
        inside(|endpoint, _| {
            *lock(&endpoint.shutdown) = Some(shutdown);
            *lock(&endpoint.cancel) = Some(cancel);
            *lock(&endpoint.handler) = Some(handler);
            endpoint.route.changed.wake();
            Ok(Value::Undefined)
        })
    }
    "answerWith" => fn answer_with(args) {
        let answer = args.callback(0).ok_or_else(|| error("missing call handler"))?;
        inside(|endpoint, _| { *lock(&endpoint.on_answer) = Some(answer); Ok(Value::Undefined) })
    }
    "replyHead" => fn reply_head(args) {
        let id = args.u32(0);
        let status = u16::try_from(args.u32(1)).map_err(error)?;
        let headers = parsed_pairs(args.input(2))?;
        inside(|endpoint, _| {
            let queued = lock(&endpoint.pending).get(&id).is_some_and(|send| send.try_send(Event::Head { status, headers }).is_ok());
            Ok(queued.into())
        })
    }
    "replyChunk" => fn reply_chunk(args) {
        let id = args.u32(0);
        let bytes = args.bytes(1).ok_or_else(|| error("response chunks must be bytes"))?;
        send_response(id, Event::Chunk(bytes), false)
    }
    "replyEnd" => fn reply_end(args) {
        send_response(args.u32(0), Event::End, true)
    }
    "readBody" => fn read_body(args) {
        let id = args.u32(0);
        let (endpoint, chunks) = inside(|endpoint, _| Ok((Arc::clone(endpoint), lock(&endpoint.bodies).remove(&id))))?;
        let Some(mut chunks) = chunks else { return Err(error("the request is over; its body can no longer be read")) };
        let (later, settle) = Later::deferred();
        crate::runtime::spawn(async move {
            match chunks.next().await {
                Some(Ok(bytes)) => {
                    if lock(&endpoint.pending).contains_key(&id) {
                        lock(&endpoint.bodies).insert(id, chunks);
                    }
                    settle.ok(Value::from(bytes.to_vec()));
                }
                Some(Err(why)) => settle.fail(error(why)),
                None => settle.ok(Value::Null),
            }
        });
        Ok(Value::Later(later))
    }
    "dropBody" => fn drop_body(args) {
        inside(|endpoint, _| { lock(&endpoint.bodies).remove(&args.u32(0)); Ok(Value::Undefined) })
    }
    "replyFailed" => fn failed(args) {
        inside(|endpoint, _| { lock(&endpoint.pending).remove(&args.u32(0)); Ok(Value::Undefined) })
    }
    "call" => fn call(args) {
        let line = args.string(0);
        inside(|endpoint, _| Ok(endpoint.on_call.call(vec![line.into()]).into()))
    }
    "exit" => fn exit(args) {
        let code = args.u32(0) as i32;
        args.exit(code);
        Ok(Value::Undefined)
    }
}

crate::host::binding::natives! { pub(crate) LAUNCHER:
    "startAppBackend" => fn start(args) {
        let mut options: Options = serde_json::from_value(args.json(0).ok_or_else(|| error("missing backend options"))?).map_err(error)?;
        let on_exit = args.callback(1).ok_or_else(|| error("missing backend exit callback"))?;
        let on_call = args.callback(2).ok_or_else(|| error("missing backend call callback"))?;
        let hold = args.hold();
        if !is_route(&options.route) || options.app.is_empty() || !options.app.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return Err(error("invalid application backend identity"));
        }
        options.root = options.root.canonicalize().map_err(error)?;
        let prefix = format!("/app/{}/backend/", options.app);
        let physical = options.dirs.iter().map(|path| under(&options.root, path).map_err(error)).collect::<Result<Vec<_>, _>>()?;
        let dirs = physical.iter().map(|path| Dir::open_ambient_dir(path, cap_std::ambient_authority()).map(|dir| (path.clone(), dir)).map_err(error)).collect::<Result<Vec<_>, _>>()?;
        let loader = Loader { prefix: prefix.clone(), dirs };
        modules::Loader::load(&loader, &format!("{SCHEME}:{}", options.entry)).map_err(error)?;
        if options.data.file_name().and_then(|name| name.to_str()) != Some(options.app.as_str()) || !options.data.is_absolute() {
            return Err(error("invalid application data directory"));
        }
        std::fs::create_dir_all(&options.data).map_err(error)?;
        if std::fs::symlink_metadata(&options.data).map_err(error)?.file_type().is_symlink() {
            return Err(error("the application data directory cannot be a symbolic link"));
        }
        let data_parent = options.data.parent().ok_or_else(|| error("missing application data root"))?.canonicalize().map_err(error)?;
        options.data = options.data.canonicalize().map_err(error)?;
        if options.data.parent() != Some(data_parent.as_path()) {
            return Err(error("the application data directory is outside the application data root"));
        }
        let details = Details { dirs: physical, data: options.data.clone(), prefix };
        let route = Arc::clone(lock(&ROUTES).entry(options.route.clone()).or_insert_with(|| Arc::new(Route { state: Mutex::default(), changed: Signal::new() })));
        let endpoint = Arc::new(Endpoint {
            app: options.app.clone(), route: Arc::clone(&route), ended: OnceLock::new(),
            port: options.port, isolate: Mutex::new(None), close: Mutex::new(None), stopping: AtomicBool::new(false),
            handler: Mutex::new(None), shutdown: Mutex::new(None), cancel: Mutex::new(None), on_call, on_answer: Mutex::new(None),
            pending: Mutex::default(), bodies: Mutex::default(), next: AtomicU32::new(1),
        });
        {
            let mut state = lock(&route.state);
            if state.endpoint.is_some() { return Err(error("the application backend is already running")); }
            state.endpoint = Some(endpoint.clone());
        }
        route.changed.wake();
        let started = Arc::clone(&endpoint);
        if let Err(err) = std::thread::Builder::new().name(format!("{}-backend", options.app))
            .spawn(move || run(options, loader, details, started, on_exit, hold)) {
            _ = endpoint.ended.set(format!("did not start: {err}"));
            route.left(&endpoint);
            return Err(error(err));
        }
        Ok(Value::Undefined)
    }
    "stopAppBackend" => fn stop(args) {
        if let Some(endpoint) = Route::running(&args.string(0)) { endpoint.stop(); }
        Ok(Value::Undefined)
    }
    "endAppBackend" => fn end(args) {
        let found = lock(&ROUTES).remove(&args.string(0));
        if let Some(found) = found { found.release(); }
        Ok(Value::Undefined)
    }
    "answerAppBackend" => fn answer(args) {
        if let Some(endpoint) = Route::running(&args.string(0))
            && let Some(answer) = lock(&endpoint.on_answer).as_ref() {
            answer.call(vec![args.string(1).into()]);
        }
        Ok(Value::Undefined)
    }
}

pub(crate) fn stop_all() {
    let routes: Vec<_> = lock(&ROUTES).values().cloned().collect();
    for endpoint in routes.iter().filter_map(|found| lock(&found.state).endpoint.clone()) {
        endpoint.terminate();
    }
}

mod files;
#[cfg(windows)]
mod windows;
mod worker;

#[cfg(test)]
mod tests;
