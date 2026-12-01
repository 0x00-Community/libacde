use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use crate::runtime::{FsCall, FsError, FsReply, Workspace};

use crate::host::bind;
use crate::host::binding::{Args, Error, ErrorKind, Executor, Later, Value};
use crate::host::offload;

const READERS: usize = 4;
const NOT_GIVEN: &str = "acde.fs: not given to this web";

struct Changes {
    queue: Arc<offload::Queue>,
    pending: Arc<AtomicUsize>,
}

#[cfg(target_os = "linux")]
type Watches = Arc<std::sync::Mutex<bind::Slab<Option<crate::runtime::fs::watch::Watch>>>>;

thread_local! {
    static WORKSPACE: RefCell<Option<Workspace>> = const { RefCell::new(None) };
    static CHANGES: RefCell<Option<Changes>> = const { RefCell::new(None) };
    #[cfg(target_os = "linux")]
    static WATCHES: Watches = Watches::default();
}

fn readers() -> Arc<offload::Pool> {
    static POOL: OnceLock<Arc<offload::Pool>> = OnceLock::new();
    POOL.get_or_init(|| Arc::new(offload::Pool::new("acde-fs", READERS))).clone()
}

pub fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>, workspace: Workspace) {
    adopt(workspace);
    let fs = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, fs, FS);
    bind::set(scope, natives, "fs", fs.into());
}

pub(crate) fn adopt(workspace: Workspace) {
    WORKSPACE.with(|w| *w.borrow_mut() = Some(workspace));
}

fn workspace() -> Result<Workspace, Error> {
    WORKSPACE.with(|w| w.borrow().clone()).ok_or_else(|| Error::new(ErrorKind::Error, NOT_GIVEN))
}

pub(crate) fn export(path: &str) -> Option<crate::runtime::Outgoing> {
    let workspace = WORKSPACE.with(|w| w.borrow().clone())?;
    match workspace.call(FsCall::Export { path: path.to_owned() }) {
        Ok(FsReply::Export(outgoing)) => Some(outgoing),
        Ok(_) => None,
        Err(FsError { status, message, .. }) => {
            log::warn!("{path} is not given out ({status}): {message}");
            None
        }
    }
}

fn failure(FsError { status, code, message }: FsError) -> Error {
    Error::failure(message, Some(i32::from(status)), code)
}

fn reply(reply: Result<FsReply, FsError>) -> Result<Value, Error> {
    Ok(match reply.map_err(failure)? {
        FsReply::Json(value) => Value::Json(value),
        FsReply::File { name, data } => Value::Object(vec![("name", name.into()), ("data", data.into())]),
        FsReply::Text { text, modified_ms, size, version } => {
            Value::Object(vec![("text", text.into()), ("modifiedMs", modified_ms.into()), ("size", size.into()), ("version", version.into())])
        }
        FsReply::Done | FsReply::Dir(_) | FsReply::Export(_) => Value::Undefined,
        FsReply::Bytes { data, modified_ms, version } => {
            let size = data.len();
            Value::Object(vec![("data", data.into()), ("modifiedMs", modified_ms.into()), ("size", size.into()), ("version", version.into())])
        }
        FsReply::Range(range) => Value::Object(vec![
            ("data", range.data.into()),
            ("offset", range.offset.into()),
            ("size", range.size.into()),
            ("modifiedMs", range.modified_ms.into()),
            ("version", range.version.into()),
        ]),
    })
}

fn read(request: impl FnOnce(&mut dyn Args) -> FsCall, args: &mut dyn Args) -> Result<Value, Error> {
    let workspace = workspace()?;
    let request = request(args);
    let pending = CHANGES.with(|c| c.borrow().as_ref().map_or(0, |c| c.pending.load(Ordering::Acquire)));
    if pending == 0 {
        return Ok(Value::Later(Later::on(readers(), move || reply(workspace.call(request)))));
    }
    queued(workspace, request)
}

fn change(request: impl FnOnce(&mut dyn Args) -> FsCall, args: &mut dyn Args) -> Result<Value, Error> {
    let workspace = workspace()?;
    let request = request(args);
    queued(workspace, request)
}

fn queued(workspace: Workspace, request: FsCall) -> Result<Value, Error> {
    let (queue, pending) = CHANGES.with(|c| {
        let mut c = c.borrow_mut();
        if c.is_none() {
            let queue = offload::Queue::new("acde-fs-changes").map_err(|e| Error::new(ErrorKind::Error, format!("acde.fs: {e}")))?;
            *c = Some(Changes { queue: Arc::new(queue), pending: Arc::default() });
        }
        let changes = c.as_ref().ok_or_else(|| Error::new(ErrorKind::Error, "acde.fs: no change queue"))?;
        Ok::<_, Error>((changes.queue.clone(), changes.pending.clone()))
    })?;
    pending.fetch_add(1, Ordering::AcqRel);
    let queue: Arc<dyn Executor> = queue;
    Ok(Value::Later(Later::on(queue, move || {
        let answer = workspace.call(request);
        pending.fetch_sub(1, Ordering::AcqRel);
        reply(answer)
    })))
}

crate::host::binding::natives! { pub(crate) FS:
    "roots" => fn roots(args) { read(|_| FsCall::Roots, args) }
    "list" => fn list(args) { read(|a| FsCall::List { root: a.string(0), path: a.text(1), hidden: a.flag(2) }, args) }
    "preview" => fn preview(args) { read(|a| FsCall::Preview { root: a.string(0), path: a.string(1) }, args) }
    "download" => fn download(args) { read(|a| FsCall::Download { root: a.string(0), path: a.string(1) }, args) }
    "locate" => fn locate(args) { read(|a| FsCall::Locate { path: a.string(0) }, args) }
    "openPath" => fn open_path(args) { read(|a| FsCall::OpenPath { root: a.string(0), path: a.string(1) }, args) }
    "mkdir" => fn mkdir(args) { change(|a| FsCall::Mkdir { root: a.string(0), path: a.string(1), options: a.given_json(2) }, args) }
    "copy" => fn copy(args) {
        change(|a| FsCall::Copy { from_root: a.string(0), from_path: a.string(1), to_root: a.string(2), to_dir: a.string(3) }, args)
    }
    "rename" => fn rename(args) { change(|a| FsCall::Rename { root: a.string(0), from: a.string(1), to: a.string(2) }, args) }
    "delete" => fn delete(args) { change(|a| FsCall::Delete { root: a.string(0), path: a.string(1) }, args) }
    "stat" => fn stat(args) { read(|a| FsCall::Stat { root: a.string(0), path: a.string(1) }, args) }
    "readText" => fn read_text(args) { read(|a| FsCall::ReadText { root: a.string(0), path: a.string(1) }, args) }
    "readBytes" => fn read_bytes(args) { read(|a| FsCall::ReadBytes { root: a.string(0), path: a.string(1) }, args) }
    "writeFile" => fn write_file(args) {
        change(|a| FsCall::WriteFile { root: a.string(0), path: a.string(1), data: a.data(2), options: a.given_json(3) }, args)
    }
    "readRange" => fn read_range(args) {
        read(|a| FsCall::ReadRange { root: a.string(0), path: a.string(1), offset: a.count(2), length: a.count(3), options: a.given_json(4) }, args)
    }
    "openWrite" => fn open_write(args) { change(|a| FsCall::OpenWrite { root: a.string(0), path: a.string(1), options: a.given_json(2) }, args) }
    "writeChunk" => fn write_chunk(args) { change(|a| FsCall::WriteChunk { id: a.string(0), offset: a.count(1), data: a.data(2) }, args) }
    "truncateWrite" => fn truncate_write(args) { change(|a| FsCall::TruncateWrite { id: a.string(0), size: a.count(1) }, args) }
    "commitWrite" => fn commit_write(args) { change(|a| FsCall::CommitWrite { id: a.string(0) }, args) }
    "abortWrite" => fn abort_write(args) { change(|a| FsCall::AbortWrite { id: a.string(0) }, args) }
    "watch" => fn watch(args) { watch_dir(args) }
    "unwatch" => fn unwatch(args) { unwatch_dir(args) }
}

#[cfg(target_os = "linux")]
fn watching(watches: &std::sync::Weak<std::sync::Mutex<bind::Slab<Option<crate::runtime::fs::watch::Watch>>>>, id: u32) -> bool {
    watches.upgrade().is_some_and(|w| w.lock().is_ok_and(|w| w.get(&id).is_some()))
}

#[cfg(target_os = "linux")]
fn watch_dir(args: &mut dyn Args) -> Result<Value, Error> {
    let workspace = workspace()?;
    let Some(callback) = args.callback(2) else {
        return Err(Error::new(ErrorKind::Type, "acde.fs.watch: the handler is not a function"));
    };
    let (root, path) = (args.string(0), args.string(1));
    let watches = WATCHES.with(Arc::clone);
    let id = watches.lock().map_err(|_| Error::new(ErrorKind::Error, "acde.fs.watch: poisoned"))?.add(None);
    Ok(Value::Later(Later::on(readers(), move || {
        let started = match workspace.call(FsCall::Watch { root, path }) {
            Ok(FsReply::Dir(dir)) => {
                let live = Arc::downgrade(&watches);
                let sink = move |changes: Vec<crate::runtime::fs::watch::Change>| {
                    if !watching(&live, id) {
                        return false;
                    }
                    let (live, args) = (live.clone(), vec![Value::Json(serde_json::to_value(&changes).unwrap_or_default())]);
                    callback.call_with(move || watching(&live, id).then_some(args), || {})
                };
                crate::runtime::fs::watch::watch(&dir, Box::new(sink)).map_err(|e| FsError { status: 500, code: "EIO", message: format!("watching: {e}") })
            }
            Ok(_) => Err(FsError { status: 500, code: "EIO", message: "watching: not a directory handle".into() }),
            Err(e) => Err(e),
        };
        let mut watches = watches.lock().map_err(|_| Error::new(ErrorKind::Error, "acde.fs.watch: poisoned"))?;
        match started {
            Ok(handle) => {
                if let Some(entry) = watches.get_mut(&id) {
                    *entry = Some(handle);
                }
                Ok(Value::from(id))
            }
            Err(e) => {
                watches.remove(&id);
                Err(failure(e))
            }
        }
    })))
}

#[cfg(target_os = "linux")]
fn unwatch_dir(args: &mut dyn Args) -> Result<Value, Error> {
    let id = args.u32(0);
    let entry = WATCHES.with(|w| w.lock().ok().and_then(|mut w| w.remove(&id)));
    drop(entry);
    Ok(Value::Undefined)
}

#[cfg(not(target_os = "linux"))]
fn watch_dir(_: &mut dyn Args) -> Result<Value, Error> {
    Ok(Value::Later(Later::on(readers(), || Err(Error::failure("acde.fs.watch: not on this platform", Some(501), "ENOSYS")))))
}

#[cfg(not(target_os = "linux"))]
fn unwatch_dir(_: &mut dyn Args) -> Result<Value, Error> {
    Ok(Value::Undefined)
}
