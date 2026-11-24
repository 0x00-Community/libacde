use std::cell::RefCell;

use crate::model::{FileFilter, OpenRequest, SaveRequest};
use crate::runtime::{Dropped, EntryKind, FsError, LentFile, LentRoot, Opened, PickedFolders, Range, Workspace};

use crate::host::binding::{Args, Error, ErrorKind, Later, Value};
use crate::host::{bind, offload};

#[derive(Clone)]
pub struct Picker {
    folders: PickedFolders,
}

enum Reply {
    Entries(Vec<(String, EntryKind)>),
    Kind(Option<EntryKind>),
    Removed(bool),
    Read(Option<(Vec<u8>, i64)>),
    Range(Option<Range>),
    Opened(Opened),
    Dropped(Vec<Dropped>),
    Done,
}

type Answer = Result<Reply, FsError>;

impl Picker {
    pub fn new(app: Option<Workspace>) -> Self {
        Self { folders: PickedFolders::lent_from(app) }
    }
}

const DROP_KEPT: std::time::Duration = std::time::Duration::from_secs(5);

thread_local! {
    static PICKER: RefCell<Option<Picker>> = const { RefCell::new(None) };
    static DROPPED: RefCell<Option<(Vec<String>, std::time::Instant)>> = const { RefCell::new(None) };
}

pub fn note_drop(files: &[String]) {
    DROPPED.with(|dropped| *dropped.borrow_mut() = Some((files.to_vec(), std::time::Instant::now())));
}

pub fn adopt(path: &str) -> Result<String, String> {
    let picker = PICKER.with(|p| p.borrow().clone()).ok_or("this web has no file handles")?;
    picker.folders.add(path).map_err(|e| e.message)
}

pub fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>, picker: Picker) {
    adopt_picker(picker);
    let object = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, object, PICKER_NATIVES);
    bind::set(scope, natives, "picker", object.into());
}

pub(crate) fn adopt_picker(picker: Picker) {
    PICKER.with(|p| *p.borrow_mut() = Some(picker));
}

fn run(work: impl FnOnce(Picker) -> Answer + Send + 'static) -> Result<Value, Error> {
    let picker = PICKER.with(|p| p.borrow().clone()).ok_or_else(|| Error::new(ErrorKind::Error, "picker: not given to this web"))?;
    Ok(Value::Later(Later::new("acde-picker", move || settle(work(picker)))))
}

fn kind(args: &mut dyn Args, i: usize) -> Option<EntryKind> {
    match args.is_string(i).then(|| args.string(i)).as_deref() {
        Some("file") => Some(EntryKind::File),
        Some("directory") => Some(EntryKind::Directory),
        _ => None,
    }
}

fn count(args: &mut dyn Args, i: usize) -> Option<u64> {
    let n = args.f64(i);
    (n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n <= 9_007_199_254_740_991.0).then_some(n as u64)
}

fn bytes(args: &mut dyn Args, i: usize, what: &str) -> Result<Vec<u8>, Error> {
    args.bytes(i).ok_or_else(|| Error::new(ErrorKind::Type, format!("picker.{what}: the data is bytes")))
}

crate::host::binding::natives! { pub(crate) PICKER_NATIVES:
    "entries" => fn entries(args) {
        let dir = args.string(0);
        run(move |picker| Ok(Reply::Entries(picker.folders.entries(&dir)?)))
    }
    "entry" => fn entry(args) {
        let (dir, name) = (args.string(0), args.string(1));
        let create = kind(args, 2);
        run(move |picker| Ok(Reply::Kind(picker.folders.child(&dir, &name, create)?)))
    }
    "remove" => fn remove(args) {
        let (dir, name) = (args.string(0), args.string(1));
        let recursive = args.bool(2);
        run(move |picker| Ok(Reply::Removed(picker.folders.remove(&dir, &name, recursive)?)))
    }
    "read" => fn read(args) {
        let path = args.string(0);
        run(move |picker| Ok(Reply::Read(picker.folders.read(&path)?.map(|contents| (contents.data, contents.modified_ms)))))
    }
    "write" => fn write(args) {
        let path = args.string(0);
        let data = bytes(args, 1, "write")?;
        run(move |picker| {
            picker.folders.write(&path, &data)?;
            Ok(Reply::Done)
        })
    }
    "readRange" => fn read_range(args) {
        let path = args.string(0);
        let (offset, length) = (count(args, 1), count(args, 2));
        let version = args.is_string(3).then(|| args.string(3));
        run(move |picker| Ok(Reply::Range(picker.folders.read_range(&path, offset, length, version)?)))
    }
    "openWrite" => fn open_write(args) {
        let path = args.string(0);
        let keep = args.bool(1);
        run(move |picker| Ok(Reply::Opened(picker.folders.open_write(&path, keep)?)))
    }
    "writeChunk" => fn write_chunk(args) {
        let id = args.string(0);
        let offset = count(args, 1);
        let data = bytes(args, 2, "writeChunk")?;
        run(move |picker| {
            picker.folders.write_chunk(&id, offset, &data)?;
            Ok(Reply::Done)
        })
    }
    "truncateWrite" => fn truncate_write(args) {
        let id = args.string(0);
        let size = count(args, 1);
        run(move |picker| {
            picker.folders.truncate_write(&id, size)?;
            Ok(Reply::Done)
        })
    }
    "commitWrite" => fn commit_write(args) {
        let id = args.string(0);
        run(move |picker| {
            picker.folders.commit_write(&id)?;
            Ok(Reply::Done)
        })
    }
    "abortWrite" => fn abort_write(args) {
        let id = args.string(0);
        run(move |picker| {
            picker.folders.abort_write(&id)?;
            Ok(Reply::Done)
        })
    }
    "dropped" => fn dropped(args) {
        let taken = DROPPED.with(|dropped| dropped.borrow_mut().take());
        let files = taken.filter(|(_, at)| at.elapsed() < DROP_KEPT).map(|(files, _)| files).unwrap_or_default();
        run(move |picker| Ok(Reply::Dropped(picker.folders.lend_dropped(&files))))
    }
}

fn settle(answer: Answer) -> Result<Value, Error> {
    Ok(match answer {
        Ok(Reply::Kind(None) | Reply::Read(None) | Reply::Range(None)) => Value::Null,
        Ok(Reply::Range(Some(range))) => Value::Object(vec![
            ("bytes", range.data.into()),
            ("offset", range.offset.into()),
            ("size", range.size.into()),
            ("lastModified", range.modified_ms.into()),
            ("version", range.version.into()),
        ]),
        Ok(Reply::Opened(opened)) => Value::Object(vec![("id", opened.id.into()), ("size", opened.size.into())]),
        Ok(Reply::Kind(Some(kind))) => kind.as_str().into(),
        Ok(Reply::Removed(removed)) => removed.into(),
        Ok(Reply::Done) => Value::Undefined,
        Ok(Reply::Dropped(dropped)) => Value::Array(
            dropped
                .into_iter()
                .map(|Dropped { name, label, kind, writable }| {
                    Value::Object(vec![("name", name.into()), ("label", label.into()), ("kind", kind.as_str().into()), ("writable", writable.into())])
                })
                .collect(),
        ),
        Ok(Reply::Entries(children)) => Value::Array(
            children
                .into_iter()
                .filter(|(_, kind)| matches!(kind, EntryKind::File | EntryKind::Directory))
                .map(|(name, kind)| Value::Object(vec![("name", name.into()), ("kind", kind.as_str().into())]))
                .collect(),
        ),
        Ok(Reply::Read(Some((data, modified_ms)))) => Value::Object(vec![("bytes", data.into()), ("lastModified", modified_ms.into())]),
        Err(FsError { status, code, message }) => return Err(Error::failure(message, Some(i32::from(status)), code)),
    })
}

type Chosen = Result<Option<(String, LentRoot)>, String>;

pub fn pick_folder(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let owner = bind::arg_string(scope, &args, 0);
    let title = bind::arg_string(scope, &args, 1);
    let writable = bind::arg_bool(scope, &args, 2);
    let platform = crate::host::rt::current().platform();
    let choose = move || -> Chosen {
        let Some(path) = platform.choose_folder(&title)? else { return Ok(None) };
        let label = std::path::Path::new(&path).file_name().map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
        let root = LentRoot::open(label, writable, &path).map_err(|error| format!("{path}: {error}"))?;
        Ok(Some((owner, root)))
    };
    offload::run(scope, &mut rv, "acde-picker", choose, lend_chosen);
}

fn lend_chosen(scope: &mut v8::PinScope, resolver: v8::Local<v8::PromiseResolver>, chosen: Chosen) {
    let lent = chosen.and_then(|chosen| {
        let Some((owner, root)) = chosen else { return Ok(None) };
        let label = root.label.clone();
        crate::host::web::lend(&owner, root).map(|name| Some((name, label))).map_err(|error| error.message)
    });
    let picked = lent.map(|lent| match lent {
        Some((name, label)) => crate::js_object!(scope, {"name" => name, "label" => label}).into(),
        None => v8::null(scope).into(),
    });
    answer(scope, resolver, picked);
}

struct Files {
    owner: String,
    files: Vec<LentFile>,
    save: bool,
}

type ChosenFiles = Result<Option<Files>, String>;

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct Filter {
    name: String,
    globs: Vec<String>,
    mimes: Vec<String>,
}

fn filters(given: Option<serde_json::Value>) -> Vec<FileFilter> {
    let given: Vec<Filter> = given.and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default();
    given.into_iter().map(|Filter { name, globs, mimes }| FileFilter { name, globs, mimes }).collect()
}

fn opened(paths: Vec<String>, writable: bool) -> Result<Vec<LentFile>, String> {
    paths.iter().map(|path| LentFile::open(path, writable).map_err(|error| format!("{path}: {error}"))).collect()
}

pub fn pick_files(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let mut given = bind::Args { scope: &mut *scope, args: &args };
    let (owner, title, multiple, filters) = (given.string(0), given.string(1), given.flag(2).unwrap_or(false), filters(given.json(3)));
    let request = OpenRequest { title, multiple, directory: false, filters };
    let platform = crate::host::rt::current().platform();
    let choose = move || -> ChosenFiles {
        let Some(paths) = platform.open_files(request)? else { return Ok(None) };
        Ok(Some(Files { owner, files: opened(paths, false)?, save: false }))
    };
    offload::run(scope, &mut rv, "acde-picker", choose, lend_files);
}

pub fn pick_save(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let mut given = bind::Args { scope: &mut *scope, args: &args };
    let (owner, title, name, filters) = (given.string(0), given.string(1), given.string(2), filters(given.json(3)));
    let request = SaveRequest { title, name, filters };
    let platform = crate::host::rt::current().platform();
    let choose = move || -> ChosenFiles {
        let Some(path) = platform.save_file(request)? else { return Ok(None) };
        Ok(Some(Files { owner, files: opened(vec![path], true)?, save: true }))
    };
    offload::run(scope, &mut rv, "acde-picker", choose, lend_files);
}

fn lend_files(scope: &mut v8::PinScope, resolver: v8::Local<v8::PromiseResolver>, chosen: ChosenFiles) {
    let Ok(Some(Files { owner, files, save })) = chosen else {
        let picked = chosen.map(|_| v8::null(scope).into());
        return answer(scope, resolver, picked);
    };
    let mut lent = Vec::new();
    for file in files {
        let (label, writable) = (file.label.clone(), file.writable);
        match crate::host::web::lend_file(&owner, file) {
            Ok(name) => lent.push(crate::js_object!(scope, {"name" => name, "label" => label, "writable" => writable}).into()),
            Err(error) => return answer(scope, resolver, Err(error.message)),
        }
    }
    let picked = match save {
        true => lent.first().copied().unwrap_or_else(|| v8::null(scope).into()),
        false => {
            let list = v8::Array::new_with_elements(scope, &lent);
            crate::js_object!(scope, {"files" => v8::Local::<v8::Value>::from(list)}).into()
        }
    };
    answer(scope, resolver, Ok(picked));
}

fn answer(scope: &mut v8::PinScope, resolver: v8::Local<v8::PromiseResolver>, picked: Result<v8::Local<v8::Value>, String>) {
    match picked {
        Ok(value) => {
            resolver.resolve(scope, value);
        }
        Err(message) => {
            let text = bind::string(scope, &message);
            let error = v8::Exception::error(scope, text);
            resolver.reject(scope, error);
        }
    }
}
