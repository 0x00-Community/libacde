use std::cell::RefCell;

use crate::model::{FileFilter, MessageBoxAnswer, MessageBoxRequest, OpenRequest, SaveRequest};
use crate::runtime::{Dropped, EntryKind, FsError, LentFile, LentRoot, Opened, PickedFolders, Range, Workspace};

use crate::host::bind;
use crate::host::binding::{Args, Error, ErrorKind, Later, Runner, Value};

#[derive(Clone)]
pub struct Picker {
    folders: PickedFolders,
}

enum Reply {
    Entries(Vec<(String, EntryKind)>),
    Kind(Option<EntryKind>),
    Removed(bool),
    Same(bool),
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
    static ACTIVATED: RefCell<Option<std::time::Instant>> = const { RefCell::new(None) };
}

pub fn note_drop(files: &[String]) {
    DROPPED.with(|dropped| *dropped.borrow_mut() = Some((files.to_vec(), std::time::Instant::now())));
}

pub fn note_input() {
    ACTIVATED.with(|at| *at.borrow_mut() = Some(std::time::Instant::now()));
}

fn activated() -> bool {
    ACTIVATED.with(|at| at.borrow().is_some_and(|at| at.elapsed() < DROP_KEPT))
}

pub(crate) fn export(key: &str) -> Option<crate::runtime::Outgoing> {
    let picker = PICKER.with(|p| p.borrow().clone())?;
    picker.folders.export(key).inspect_err(|error| log::warn!("{key} is not given out ({}): {}", error.status, error.message)).ok()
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
    "same" => fn same(args) {
        let (a, b) = (args.string(0), args.string(1));
        let Some(kind) = kind(args, 2) else {
            return Err(Error::new(ErrorKind::Type, "picker.same: the kind is file or directory"));
        };
        run(move |picker| Ok(Reply::Same(picker.folders.same(&a, &b, kind)?)))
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
    "pasted" => fn pasted(args) {
        let picker = PICKER.with(|p| p.borrow().clone()).ok_or_else(|| Error::new(ErrorKind::Error, "picker: not given to this web"))?;
        if !activated() {
            return Ok(Value::Array(Vec::new()));
        }
        let (later, settle) = Later::deferred();
        let lend = move |paths: Vec<std::path::PathBuf>| {
            let paths: Vec<String> = paths.iter().filter_map(|path| path.to_str().map(str::to_owned)).collect();
            match settle_dropped(picker.folders.lend_dropped(&paths)) {
                Ok(value) => settle.ok(value),
                Err(error) => settle.fail(error),
            }
        };
        crate::host::webnative::clipboard_files(Box::new(lend))?;
        Ok(Value::Later(later))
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
        Ok(Reply::Removed(yes) | Reply::Same(yes)) => yes.into(),
        Ok(Reply::Done) => Value::Undefined,
        Ok(Reply::Dropped(dropped)) => return settle_dropped(dropped),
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

fn settle_dropped(dropped: Vec<Dropped>) -> Result<Value, Error> {
    Ok(Value::Array(
        dropped
            .into_iter()
            .map(|Dropped { name, label, kind, writable }| {
                Value::Object(vec![("name", name.into()), ("label", label.into()), ("kind", kind.as_str().into()), ("writable", writable.into())])
            })
            .collect(),
    ))
}

type Chosen = Result<Option<(String, LentRoot)>, String>;

fn lend_chosen(chosen: Chosen) -> Result<Value, Error> {
    let lent = chosen.and_then(|chosen| {
        let Some((owner, root)) = chosen else { return Ok(None) };
        let label = root.label.clone();
        crate::host::web::lend(&owner, root).map(|name| Some((name, label))).map_err(|error| error.message)
    });
    match lent {
        Ok(Some((name, label))) => Ok(Value::Object(vec![("name", name.into()), ("label", label.into())])),
        Ok(None) => Ok(Value::Null),
        Err(message) => Err(Error::new(ErrorKind::Error, message)),
    }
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

fn opened(paths: Vec<String>, open: fn(&str) -> std::io::Result<LentFile>) -> Result<Vec<LentFile>, String> {
    paths.iter().map(|path| open(path).map_err(|error| format!("{path}: {error}"))).collect()
}

const LENT_FILE: &str = "lent-file:";

fn start_folder(owner: &str, given: Option<String>) -> Option<String> {
    let given = given.filter(|given| !given.is_empty())?;
    let folder = match given.strip_prefix(LENT_FILE) {
        Some(name) => crate::host::web::lent_file(owner, name)?.folder(),
        None => crate::host::web::place_dir(&given),
    };
    folder.filter(|folder| std::path::Path::new(folder).is_dir())
}

fn permitted(answer: Result<bool, String>) -> Result<Value, Error> {
    answer.map(Value::from).map_err(|message| Error::new(ErrorKind::Error, message))
}

fn lend_files(chosen: ChosenFiles) -> Result<Value, Error> {
    let Files { owner, files, save } = match chosen {
        Ok(Some(files)) => files,
        Ok(None) => return Ok(Value::Null),
        Err(message) => return Err(Error::new(ErrorKind::Error, message)),
    };
    let mut lent = Vec::new();
    for file in files {
        let (label, writable) = (file.label.clone(), file.writable);
        let name = crate::host::web::lend_file(&owner, file).map_err(|error| Error::new(ErrorKind::Error, error.message))?;
        lent.push(Value::Object(vec![("name", name.into()), ("label", label.into()), ("writable", writable.into())]));
    }
    Ok(match save {
        true => lent.into_iter().next().unwrap_or(Value::Null),
        false => Value::Object(vec![("files", Value::Array(lent))]),
    })
}

fn picked<T: Send + 'static>(choose: impl FnOnce() -> T + Send + 'static, lend: fn(T) -> Result<Value, Error>) -> Result<Value, Error> {
    Ok(Value::Later(Later::then(Runner::Thread("acde-picker"), move || Ok(choose()), lend)))
}

fn chosen_paths(chosen: Result<Option<Vec<String>>, String>) -> Result<Value, Error> {
    match chosen {
        Ok(Some(paths)) => Ok(Value::Object(vec![("paths", Value::Array(paths.into_iter().map(Value::from).collect()))])),
        Ok(None) => Ok(Value::Null),
        Err(message) => Err(Error::new(ErrorKind::Error, message)),
    }
}

#[derive(serde::Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct MessageBox {
    r#type: String,
    title: String,
    message: String,
    detail: String,
    buttons: Vec<String>,
    default_id: usize,
    cancel_id: usize,
    checkbox_label: String,
    checkbox_checked: bool,
}

fn message_box(given: Option<serde_json::Value>) -> Result<MessageBoxRequest, Error> {
    let given: MessageBox =
        given.map(serde_json::from_value).transpose().map_err(|e| Error::new(ErrorKind::Type, format!("messageBox: {e}")))?.unwrap_or_default();
    let buttons = if given.buttons.is_empty() { vec!["OK".to_owned()] } else { given.buttons };
    let last = buttons.len() - 1;
    Ok(MessageBoxRequest {
        kind: given.r#type,
        title: given.title,
        message: given.message,
        detail: given.detail,
        default_id: given.default_id.min(last),
        cancel_id: given.cancel_id.min(last),
        buttons,
        checkbox_label: given.checkbox_label,
        checkbox_checked: given.checkbox_checked,
    })
}

fn answered(answer: Result<Option<MessageBoxAnswer>, String>) -> Result<Value, Error> {
    match answer {
        Ok(Some(MessageBoxAnswer { response, checkbox_checked })) => {
            Ok(Value::Object(vec![("response", (response as f64).into()), ("checkboxChecked", checkbox_checked.into())]))
        }
        Ok(None) => Ok(Value::Null),
        Err(message) => Err(Error::new(ErrorKind::Error, message)),
    }
}

crate::host::binding::natives! { pub(crate) PICK:
    "messageBox" => fn show_message_box(args) {
        let request = message_box(args.given_json(0))?;
        let platform = crate::host::sys::platform()?;
        picked(move || platform.message_box(request), answered)
    }
    "pickPaths" => fn pick_paths(args) {
        let kind = args.text(0).unwrap_or_default();
        let (title, multiple, filters) = (args.text(1).unwrap_or_default(), args.flag(2).unwrap_or(false), filters(args.given_json(3)));
        let name = args.text(4).unwrap_or_default();
        let platform = crate::host::sys::platform()?;
        match kind.as_str() {
            "open" | "folder" => {
                let request = OpenRequest { title, multiple, directory: kind == "folder", filters, start_in: None };
                picked(move || platform.open_files(request), chosen_paths)
            }
            "save" => {
                let request = SaveRequest { title, name, filters, start_in: None };
                picked(move || platform.save_file(request).map(|path| path.map(|path| vec![path])), chosen_paths)
            }
            other => Err(Error::new(ErrorKind::Type, format!("pickPaths: kind is open, save or folder, not {other:?}"))),
        }
    }
    "pickFolder" => fn pick_folder(args) {
        let owner = args.string(0);
        let title = args.string(1);
        let writable = args.bool(2);
        let platform = crate::host::sys::platform()?;
        picked(
            move || -> Chosen {
                let Some(path) = platform.choose_folder(&title)? else { return Ok(None) };
                let label = std::path::Path::new(&path).file_name().map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
                let root = LentRoot::open(label, writable, &path).map_err(|error| format!("{path}: {error}"))?;
                Ok(Some((owner, root)))
            },
            lend_chosen,
        )
    }
    "pickFiles" => fn pick_files(args) {
        let (owner, title) = (args.text(0).unwrap_or_default(), args.text(1).unwrap_or_default());
        let (multiple, filters) = (args.flag(2).unwrap_or(false), filters(args.given_json(3)));
        let start_in = start_folder(&owner, args.text(4));
        let request = OpenRequest { title, multiple, directory: false, filters, start_in };
        let platform = crate::host::sys::platform()?;
        picked(
            move || -> ChosenFiles {
                let Some(paths) = platform.open_files(request)? else { return Ok(None) };
                Ok(Some(Files { owner, files: opened(paths, LentFile::open_asking)?, save: false }))
            },
            lend_files,
        )
    }
    "pickSave" => fn pick_save(args) {
        let (owner, title, name) = (args.text(0).unwrap_or_default(), args.text(1).unwrap_or_default(), args.text(2).unwrap_or_default());
        let start_in = start_folder(&owner, args.text(4));
        let request = SaveRequest { title, name, filters: filters(args.given_json(3)), start_in };
        let platform = crate::host::sys::platform()?;
        picked(
            move || -> ChosenFiles {
                let Some(path) = platform.save_file(request)? else { return Ok(None) };
                Ok(Some(Files { owner, files: opened(vec![path], |path| LentFile::open(path, true))?, save: true }))
            },
            lend_files,
        )
    }
    "permitWrite" => fn permit_write(args) {
        let (owner, name) = (args.text(0).unwrap_or_default(), args.text(1).unwrap_or_default());
        let (title, detail) = (args.text(2).unwrap_or_default(), args.text(3).unwrap_or_default());
        let buttons: Vec<String> = args.given_json(4).and_then(|value| serde_json::from_value(value).ok()).unwrap_or_default();
        let buttons = if buttons.len() == 2 { buttons } else { vec!["Allow".to_owned(), "Don't Allow".to_owned()] };
        let Some(file) = crate::host::web::lent_file(&owner, &name) else {
            return Err(Error::new(ErrorKind::Error, format!("{name} is not a file lent to {owner}")));
        };
        if file.may_write() || !file.asks() {
            return Ok(file.may_write().into());
        }
        let platform = crate::host::sys::platform()?;
        picked(
            move || -> Result<bool, String> {
                let request = MessageBoxRequest { kind: "question".to_owned(), message: title, detail, buttons, default_id: 1, cancel_id: 1, ..Default::default() };
                let answer = platform.message_box(request)?.map(|answer| answer.response);
                let granted = answer == Some(0) && file.grant();
                log::info!("{owner}: writing {} is {} ({answer:?})", file.label, if granted { "allowed" } else { "not allowed" });
                Ok(granted)
            },
            permitted,
        )
    }
}
