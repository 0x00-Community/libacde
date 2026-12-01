use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use crate::storage::Lease;
use crate::storage::idb::{Direction, Error, ErrorKind, Event, Fetch, Id, Idb, Mode, Op, Range, Record, Reply, Schema, Sink, Source};

use crate::host::bind;
use crate::host::binding::{Args, Callback, Error as JsFailure, ErrorKind as JsKind, Input, Value};

struct State {
    lease: Lease,
    owner: u64,
    sink: Sink,
    on_event: Arc<Mutex<Option<Callback>>>,
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(idb) = self.lease.idb_if_open() {
            idb.owner_gone(self.owner);
        }
    }
}

crate::host::realm::realm_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

pub fn install(scope: &mut v8::PinScope, storage: v8::Local<v8::Object>, lease: Lease) {
    adopt(lease);
    let idb = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, idb, IDB);
    bind::set(scope, storage, "idb", idb.into());
}

pub(crate) fn adopt(lease: Lease) {
    let owner = crate::storage::idb::new_owner();
    let on_event: Arc<Mutex<Option<Callback>>> = Arc::default();
    let listener = on_event.clone();
    let sink: Sink = Arc::new(move |event| {
        let callback = listener.lock().ok().and_then(|c| c.clone());
        if let Some(callback) = callback {
            callback.call(vec![self::event(&event)]);
        }
    });
    STATE.with(|s| *s.borrow_mut() = Some(State { lease, owner, sink, on_event }));
}

pub fn clear() {
    let state = STATE.with(|s| s.borrow_mut().take());
    drop(state);
}

fn released() -> JsFailure {
    JsFailure::new(JsKind::Error, "indexedDB: released")
}

fn with_idb<R>(f: impl FnOnce(&Idb, u64, &Sink) -> R) -> Result<R, JsFailure> {
    let found = STATE.with(|s| s.borrow().as_ref().map(|s| (s.lease.clone(), s.owner, s.sink.clone())));
    let (lease, owner, sink) = found.ok_or_else(released)?;
    Ok(f(lease.idb(), owner, &sink))
}

fn int_of(item: &Input) -> i64 {
    match item {
        Input::Number(n) => *n as i64,
        Input::Bool(b) => i64::from(*b),
        Input::String(s) => s.trim().parse::<f64>().map_or(0, |n| n as i64),
        _ => 0,
    }
}

fn bytes_of(item: &Input) -> Vec<u8> {
    item.bytes().map(<[u8]>::to_vec).unwrap_or_default()
}

struct Read<'a> {
    args: &'a mut dyn Args,
    owner: u64,
}

impl Read<'_> {
    fn new(args: &mut dyn Args) -> Result<Read<'_>, JsFailure> {
        let owner = STATE.with(|s| s.borrow().as_ref().map(|s| s.owner)).ok_or_else(released)?;
        Ok(Read { args, owner })
    }

    fn number(&mut self, i: usize) -> f64 {
        self.args.f64(i)
    }

    fn uint(&mut self, i: usize) -> u64 {
        let n = self.number(i);
        if n.is_finite() && n >= 0.0 { n as u64 } else { 0 }
    }

    fn int(&mut self, i: usize) -> i64 {
        self.number(i) as i64
    }

    fn id(&mut self, i: usize) -> Id {
        Id { owner: self.owner, local: self.uint(i) }
    }

    fn flag(&mut self, i: usize) -> bool {
        self.args.bool(i)
    }

    fn bytes(&mut self, i: usize) -> Option<Vec<u8>> {
        self.args.bytes(i)
    }

    fn text(&mut self, i: usize) -> Box<[u16]> {
        self.args.utf16(i).into()
    }

    fn string(&mut self, i: usize) -> Option<String> {
        self.args.is_string(i).then(|| self.args.string(i))
    }

    fn range(&mut self, i: usize) -> Range {
        let lower = self.bytes(i).map(|key| (key, self.flag(i + 1)));
        let upper = self.bytes(i + 2).map(|key| (key, self.flag(i + 3)));
        Range { lower, upper }
    }

    fn source(&mut self, i: usize) -> Source {
        let id = self.int(i + 1);
        if self.flag(i) { Source::Index(id) } else { Source::Store(id) }
    }

    fn direction(&mut self, i: usize) -> Direction {
        match self.uint(i) {
            1 => Direction::NextUnique,
            2 => Direction::Prev,
            3 => Direction::PrevUnique,
            _ => Direction::Next,
        }
    }

    fn pairs(&mut self, i: usize) -> Vec<(Input, Input)> {
        let Input::Array(items) = self.args.input(i) else { return Vec::new() };
        let mut items = items.into_iter();
        std::iter::from_fn(|| Some((items.next()?, items.next()?))).collect()
    }

    fn send(&mut self, body: Op) -> Result<Value, JsFailure> {
        let (db, tx, op) = (self.uint(0), self.id(1), self.uint(2));
        with_idb(move |idb, _, _| idb.op(db, tx, op, body)).map(|()| Value::Undefined)
    }
}

crate::host::binding::natives! { pub(crate) IDB:
    "onEvent" => fn on_event(args) {
        let callback = args.callback(0);
        STATE.with(|s| {
            if let Some(state) = s.borrow().as_ref()
                && let Ok(mut slot) = state.on_event.lock()
            {
                *slot = callback;
            }
        });
        Ok(Value::Undefined)
    }
    "open" => fn open(args) {
        let mut a = Read::new(args)?;
        let name = a.text(0);
        let req = a.id(1);
        let version = (!a.args.is_undefined(2)).then(|| a.uint(2));
        with_idb(move |idb, _, sink| idb.open_database(&name, req, version, sink.clone())).map(|()| Value::Undefined)
    }
    "deleteDatabase" => fn delete_database(args) {
        let mut a = Read::new(args)?;
        let name = a.text(0);
        let req = a.id(1);
        with_idb(move |idb, _, sink| idb.delete_database(&name, req, sink.clone())).map(|()| Value::Undefined)
    }
    "databases" => fn databases(args) {
        match with_idb(|idb, _, _| idb.databases())? {
            Ok(list) => Ok(Value::Array(
                list.iter().map(|(name, version)| Value::Array(vec![Value::Utf16(name.to_vec()), (*version as f64).into()])).collect(),
            )),
            Err(e) => Err(JsFailure::new(JsKind::Error, format!("UnknownError: {}", e.message))),
        }
    }
    "begin" => fn begin(args) {
        let mut a = Read::new(args)?;
        let db = a.uint(0);
        let tx = a.id(1);
        let conn = a.id(2);
        let scope_ids: Vec<i64> = a.args.input(3).items().iter().map(int_of).collect();
        let mode = if a.uint(4) == 1 { Mode::ReadWrite } else { Mode::ReadOnly };
        with_idb(move |idb, _, _| idb.begin(db, tx, conn, scope_ids, mode)).map(|()| Value::Undefined)
    }
    "commit" => fn commit(args) {
        let mut a = Read::new(args)?;
        let (db, tx) = (a.uint(0), a.id(1));
        with_idb(move |idb, _, _| idb.commit(db, tx)).map(|()| Value::Undefined)
    }
    "abort" => fn abort(args) {
        let mut a = Read::new(args)?;
        let (db, tx) = (a.uint(0), a.id(1));
        with_idb(move |idb, _, _| idb.abort(db, tx)).map(|()| Value::Undefined)
    }
    "close" => fn close(args) {
        let mut a = Read::new(args)?;
        let (db, conn) = (a.uint(0), a.id(1));
        with_idb(move |idb, _, _| idb.close(db, conn)).map(|()| Value::Undefined)
    }
    "acknowledge" => fn acknowledge(args) {
        let mut a = Read::new(args)?;
        let (db, conn) = (a.uint(0), a.id(1));
        with_idb(move |idb, _, _| idb.acknowledge(db, conn)).map(|()| Value::Undefined)
    }
    "put" => fn put(args) {
        let mut a = Read::new(args)?;
        let store = a.int(3);
        let key = a.bytes(4).unwrap_or_default();
        let value = a.bytes(5).unwrap_or_default();
        let indexes: Vec<(i64, Vec<u8>)> = a.pairs(6).iter().map(|(index, key)| (int_of(index), bytes_of(key))).collect();
        let overwrite = a.flag(7);
        let generator = (!a.args.is_undefined(8)).then(|| a.number(8));
        a.send(Op::Put { store, key, value, indexes, overwrite, generator })
    }
    "remove" => fn remove(args) {
        let mut a = Read::new(args)?;
        let store = a.int(3);
        let range = a.range(4);
        a.send(Op::Delete { store, range })
    }
    "clear" => fn clear_store(args) {
        let mut a = Read::new(args)?;
        let store = a.int(3);
        a.send(Op::Clear { store })
    }
    "get" => fn get(args) {
        let mut a = Read::new(args)?;
        let source = a.source(3);
        let range = a.range(5);
        let fetch = if a.flag(9) { Fetch::Records } else { Fetch::Keys };
        let count = Some(a.uint(10)).filter(|n| *n > 0).map(|n| n.min(u64::from(u32::MAX)) as u32);
        let direction = a.direction(11);
        a.send(Op::Get { source, range, fetch, count, direction })
    }
    "count" => fn count(args) {
        let mut a = Read::new(args)?;
        let source = a.source(3);
        let range = a.range(5);
        a.send(Op::Count { source, range })
    }
    "cursor" => fn cursor(args) {
        let mut a = Read::new(args)?;
        let source = a.source(3);
        let range = a.range(5);
        let direction = a.direction(9);
        let position = a.bytes(10).map(|key| (key, a.bytes(11)));
        let key = a.bytes(12);
        let primary_key = a.bytes(13);
        let advance = a.uint(14).clamp(1, u64::from(u32::MAX)) as u32;
        let values = a.flag(15);
        a.send(Op::Cursor { source, range, direction, position, key, primary_key, advance, values })
    }
    "createStore" => fn create_store(args) {
        let mut a = Read::new(args)?;
        let id = a.int(3);
        let name = a.text(4);
        let key_path = a.string(5);
        let auto_increment = a.flag(6);
        a.send(Op::CreateStore { id, name, key_path, auto_increment })
    }
    "deleteStore" => fn delete_store(args) {
        let mut a = Read::new(args)?;
        let store = a.int(3);
        a.send(Op::DeleteStore { store })
    }
    "renameStore" => fn rename_store(args) {
        let mut a = Read::new(args)?;
        let store = a.int(3);
        let name = a.text(4);
        a.send(Op::RenameStore { store, name })
    }
    "createIndex" => fn create_index(args) {
        let mut a = Read::new(args)?;
        let id = a.int(3);
        let store = a.int(4);
        let name = a.text(5);
        let key_path = a.string(6).unwrap_or_default();
        let unique = a.flag(7);
        let multi_entry = a.flag(8);
        a.send(Op::CreateIndex { id, store, name, key_path, unique, multi_entry })
    }
    "indexEntries" => fn index_entries(args) {
        let mut a = Read::new(args)?;
        let index = a.int(3);
        let entries: Vec<(Vec<u8>, Vec<u8>)> = a.pairs(4).iter().map(|(key, pk)| (bytes_of(key), bytes_of(pk))).collect();
        a.send(Op::IndexEntries { index, entries })
    }
    "deleteIndex" => fn delete_index(args) {
        let mut a = Read::new(args)?;
        let index = a.int(3);
        a.send(Op::DeleteIndex { index })
    }
    "renameIndex" => fn rename_index(args) {
        let mut a = Read::new(args)?;
        let index = a.int(3);
        let name = a.text(4);
        a.send(Op::RenameIndex { index, name })
    }
}

fn error_name(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::Constraint => "ConstraintError",
        ErrorKind::Version => "VersionError",
        ErrorKind::Abort => "AbortError",
        ErrorKind::Unknown => "UnknownError",
    }
}

fn error(error: &Error) -> Value {
    Value::Object(vec![("name", error_name(error.kind).into()), ("message", error.message.as_str().into())])
}

fn text(units: &[u16]) -> Value {
    Value::Utf16(units.to_vec())
}

fn num(n: f64) -> Value {
    Value::Number(n)
}

fn schema(schema: &Schema) -> Value {
    let stores = schema
        .stores
        .iter()
        .map(|store| {
            let indexes = store
                .indexes
                .iter()
                .map(|index| {
                    Value::Object(vec![
                        ("id", num(index.id as f64)),
                        ("name", text(&index.name)),
                        ("keyPath", index.key_path.as_str().into()),
                        ("unique", index.unique.into()),
                        ("multiEntry", index.multi_entry.into()),
                    ])
                })
                .collect();
            Value::Object(vec![
                ("id", num(store.id as f64)),
                ("name", text(&store.name)),
                ("keyPath", store.key_path.clone().into()),
                ("autoIncrement", store.auto_increment.into()),
                ("generator", num(store.generator)),
                ("indexes", Value::Array(indexes)),
            ])
        })
        .collect();
    Value::Object(vec![("version", num(schema.version as f64)), ("stores", Value::Array(stores))])
}

fn bytes(data: Option<&Vec<u8>>) -> Value {
    data.map_or(Value::Null, |data| data.clone().into())
}

fn records(records: &[Record]) -> Value {
    Value::Array(
        records
            .iter()
            .map(|r| Value::Object(vec![("key", bytes(Some(&r.key))), ("primaryKey", bytes(Some(&r.primary_key))), ("value", bytes(r.value.as_ref()))]))
            .collect(),
    )
}

fn version(version: Option<u64>) -> Value {
    version.map_or(Value::Null, |v| num(v as f64))
}

fn id(id: &Id) -> Value {
    num(id.local as f64)
}

fn event(event: &Event) -> Value {
    let fields: Vec<(&'static str, Value)> = match event {
        Event::Opened { req, db, conn, schema: s } => {
            vec![("type", "opened".into()), ("req", id(req)), ("db", num(*db as f64)), ("conn", id(conn)), ("schema", schema(s))]
        }
        Event::Upgrade { req, db, conn, tx, old, schema: s } => vec![
            ("type", "upgrade".into()),
            ("req", id(req)),
            ("db", num(*db as f64)),
            ("conn", id(conn)),
            ("tx", id(tx)),
            ("old", num(*old as f64)),
            ("schema", schema(s)),
        ],
        Event::OpenFailed { req, error: e } => vec![("type", "openFailed".into()), ("req", id(req)), ("error", error(e))],
        Event::Blocked { req, old, new } => vec![("type", "blocked".into()), ("req", id(req)), ("old", num(*old as f64)), ("new", version(*new))],
        Event::VersionChange { conn, old, new } => {
            vec![("type", "versionchange".into()), ("conn", id(conn)), ("old", num(*old as f64)), ("new", version(*new))]
        }
        Event::Deleted { req, old } => vec![("type", "deleted".into()), ("req", id(req)), ("old", num(*old as f64))],
        Event::Started { tx, generators } => {
            let list = generators.iter().map(|(store, n)| Value::Array(vec![num(*store as f64), num(*n)])).collect();
            vec![("type", "started".into()), ("tx", id(tx)), ("generators", Value::Array(list))]
        }
        Event::Result { tx, op, reply } => {
            let mut fields = vec![("type", "result".into()), ("tx", id(tx)), ("op", num(*op as f64))];
            match reply {
                Reply::Done => {}
                Reply::Id(n) => fields.push(("id", num(*n as f64))),
                Reply::Count(n) => fields.push(("count", num(*n as f64))),
                Reply::Records(list) => fields.push(("records", records(list))),
                Reply::Failed(e) => fields.push(("error", error(e))),
            }
            fields
        }
        Event::Complete { tx } => vec![("type", "complete".into()), ("tx", id(tx))],
        Event::Aborted { tx, error: e } => vec![("type", "aborted".into()), ("tx", id(tx)), ("error", e.as_ref().map_or(Value::Null, error))],
        Event::ForcedClose { conn } => vec![("type", "forcedClose".into()), ("conn", id(conn))],
    };
    Value::Object(fields)
}
