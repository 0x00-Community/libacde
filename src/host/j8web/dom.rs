use std::cell::RefCell;

use j8::frame::{Error as JsError, ErrorKind as JsErrorKind, JsObject, Scope, Value as JsValue};

use crate::host::binding::{Args, Buffer, Callback, DEPTH, Done, Error, ErrorKind, Input, Later, Native, Runner, Store, Table, Value, View};

pub(super) fn create(width: u32, height: u32, scale: f32, dark: bool) -> Result<(), String> {
    if crate::host::dom::render_handle().is_some() {
        return Err("createDocument: this page has its document already".into());
    }
    let (name, resources) =
        super::with_start(|start| (start.name.clone(), start.entitled.resources.clone())).ok_or("createDocument: this realm shows no document")?;
    let loader = Some(crate::host::dom::loader());
    let options = crate::render::Options {
        base_url: Some(format!("{}/", crate::host::dom::ORIGIN)),
        resources: Some(resources),
        dark,
        name: Some(name),
        loader,
        ..Default::default()
    };
    crate::host::dom::open_document(width, height, scale, &options, super::tasks::frame_waker())
}

pub(super) fn clear() {
    crate::host::dom::close_document();
    crate::host::dom::clear_loads();
}

pub(super) const RESERVED_FROM: usize = 1 << 20;

struct J8Args<'a, 's, 'x> {
    a: &'a mut Scope<'s, 'x>,
    args: &'a [JsValue<'s>],
    held: Vec<j8::frame::ExternalCharge>,
}

impl<'s> J8Args<'_, 's, '_> {
    fn at(&self, i: usize) -> JsValue<'s> {
        self.args.get(i).copied().unwrap_or(JsValue::Undefined)
    }

    fn settled<T>(&mut self, result: Result<T, JsError>) -> Option<T> {
        result.inspect_err(|_| _ = self.a.take_exception()).ok()
    }
}

impl Args for J8Args<'_, '_, '_> {
    fn given(&mut self, i: usize) -> bool {
        !self.at(i).is_nullish()
    }

    fn is_string(&mut self, i: usize) -> bool {
        self.at(i).as_string().is_some()
    }

    fn is_undefined(&mut self, i: usize) -> bool {
        self.at(i) == JsValue::Undefined
    }

    fn utf16(&mut self, i: usize) -> Vec<u16> {
        let text = self.a.to_string(self.at(i));
        self.settled(text).map(|s| String::from(&**s).encode_utf16().collect()).unwrap_or_default()
    }

    fn input(&mut self, i: usize) -> Input {
        let value = self.at(i);
        let read = input(self.a, value, DEPTH);
        self.settled(read).unwrap_or(Input::Other)
    }

    fn f64(&mut self, i: usize) -> f64 {
        let n = self.a.to_number(self.at(i));
        self.settled(n).unwrap_or(f64::NAN)
    }

    fn bool(&mut self, i: usize) -> bool {
        self.a.to_boolean(self.at(i))
    }

    fn string(&mut self, i: usize) -> String {
        let value = self.at(i);
        if value == JsValue::Undefined {
            return String::new();
        }
        let text = self.a.to_string(value);
        self.settled(text).map(|s| String::from(&**s)).unwrap_or_default()
    }

    fn bytes(&mut self, i: usize) -> Option<Vec<u8>> {
        let bytes = <j8::Bytes as j8::FromJs>::from_js(self.a, self.at(i));
        self.settled(bytes).map(|b| b.0)
    }

    fn strings(&mut self, i: usize) -> Option<Vec<String>> {
        let list = <Vec<String> as j8::FromJs>::from_js(self.a, self.at(i));
        self.settled(list)
    }

    fn json(&mut self, i: usize) -> Option<serde_json::Value> {
        let json = <j8::Json<serde_json::Value> as j8::FromJs>::from_js(self.a, self.at(i));
        self.settled(json).map(|j| j.0)
    }

    fn with_bytes(&mut self, i: usize, f: &mut dyn FnMut(&[u8])) -> bool {
        let read = read_buffer(self.a, self.at(i), &mut *f);
        let Some(read) = self.settled(read) else { return false };
        if read.is_none() {
            f(&[]);
        }
        true
    }

    fn with_bytes_mut(&mut self, i: usize, f: &mut dyn FnMut(&mut [u8])) -> bool {
        let found = <j8::BufferRef as j8::FromJs>::from_js(self.a, self.at(i));
        let Some(buffer) = self.settled(found) else { return false };
        if immutable(buffer) {
            return false;
        }
        if buffer.with(self.a, |bytes| f(bytes)).is_none() {
            f(&mut []);
        }
        true
    }

    fn take(&mut self, i: usize) -> Option<Store> {
        let taken = <j8::Transfer as j8::FromJs>::from_js(self.a, self.at(i));
        let j8::Transfer(backing) = self.settled(taken)?;
        Some(match backing {
            j8::Backing::Owned(bytes) => Store::Owned(bytes),
            mut other => {
                let (ptr, len) = (other.as_mut_ptr(), other.len());
                unsafe { Store::from_raw(ptr, len, Box::new(other)) }
            }
        })
    }

    fn detach(&mut self, i: usize) -> bool {
        self.take(i).is_some()
    }

    fn reserve(&mut self, bytes: usize) -> bool {
        if bytes < RESERVED_FROM {
            return true;
        }
        let Some(charge) = self.a.try_charge_external(bytes) else { return false };
        self.held.push(charge);
        true
    }

    fn post(&mut self) -> crate::host::binding::Post {
        super::tasks::post()
    }

    fn hold(&mut self) -> crate::host::binding::Hold {
        super::tasks::hold(self.a)
    }

    fn exit(&mut self, code: i32) {
        self.a.stop.request();
        super::tasks::exit(code);
    }

    fn callback(&mut self, i: usize) -> Option<Callback> {
        let value = self.at(i);
        self.a.is_callable(value).then(|| super::tasks::callback(self.a, value))
    }
}

struct Settled(Done);

impl<'s> j8::IntoJs<'s> for Settled {
    fn into_js(self, a: &mut Scope<'s, '_>) -> Result<JsValue<'s>, JsError> {
        match self.0.finish() {
            Ok(value) => to_j8(a, value),
            Err(error) => Err(throw(a, &error)),
        }
    }
}

type LatestWaker = std::sync::Arc<std::sync::Mutex<Option<std::task::Waker>>>;

struct Off {
    later: Option<Later>,
    done: Option<std::sync::mpsc::Receiver<Done>>,
    waker: LatestWaker,
}

impl Off {
    fn new(later: Later) -> Self {
        Self { later: Some(later), done: None, waker: LatestWaker::default() }
    }
}

impl std::future::Future for Off {
    type Output = Done;

    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Self::Output> {
        let polled = self.get_mut().attempt(cx);
        if polled.is_ready() {
            super::tasks::owe();
        }
        polled
    }
}

impl Off {
    fn attempt(&mut self, cx: &mut std::task::Context<'_>) -> std::task::Poll<Done> {
        if let Ok(mut waker) = self.waker.lock() {
            *waker = Some(cx.waker().clone());
        }
        if let Some(Later { runner, work }) = self.later.take() {
            let (tx, rx) = std::sync::mpsc::channel();
            let waker = self.waker.clone();
            let deliver: Box<dyn FnOnce(Done) + Send> = Box::new(move |done: Done| {
                _ = tx.send(done);
                if let Some(waker) = waker.lock().ok().and_then(|mut w| w.take()) {
                    waker.wake();
                }
            });
            let started = match runner {
                Runner::Thread(thread) => std::thread::Builder::new().name(thread.into()).spawn(move || deliver(work())).map(drop).map_err(|e| e.to_string()),
                Runner::On(executor) => {
                    executor.submit(Box::new(move || deliver(work()))).then_some(()).ok_or_else(|| "the executor's threads are gone".to_owned())
                }
                Runner::Deferred(slot) => {
                    crate::host::binding::Slot::bind(&slot, deliver);
                    Ok(())
                }
            };
            if let Err(e) = started {
                return std::task::Poll::Ready(Done::Value(Err(Error::new(ErrorKind::Error, e))));
            }
            self.done = Some(rx);
        }
        match self.done.as_ref().map(std::sync::mpsc::Receiver::try_recv) {
            Some(Ok(result)) => std::task::Poll::Ready(result),
            Some(Err(std::sync::mpsc::TryRecvError::Empty)) => std::task::Poll::Pending,
            _ => std::task::Poll::Ready(Done::Value(Err(Error::new(ErrorKind::Error, "the work's thread ended without a result")))),
        }
    }
}

fn input<'s>(a: &mut Scope<'s, '_>, value: JsValue<'s>, depth: usize) -> Result<Input, JsError> {
    if value == JsValue::Undefined {
        return Ok(Input::Undefined);
    }
    if value == JsValue::Null {
        return Ok(Input::Null);
    }
    if let Some(n) = value.as_number() {
        return Ok(Input::Number(n));
    }
    if let Some(s) = value.as_string() {
        return Ok(Input::String(String::from(&**s)));
    }
    if value == JsValue::Bool(true) || value == JsValue::Bool(false) {
        return Ok(Input::Bool(value == JsValue::Bool(true)));
    }
    let Some(object) = value.as_object() else { return Ok(Input::Other) };
    let buffer =
        matches!(object.borrow().kind, j8::frame::ObjectKind::ArrayBuffer(_) | j8::frame::ObjectKind::TypedArray(..) | j8::frame::ObjectKind::DataView(_));
    if buffer {
        return Ok(Input::Bytes(read_buffer(a, value, <[u8]>::to_vec)?.unwrap_or_default()));
    }
    if depth == 0 || a.is_callable(value) {
        return Ok(Input::Other);
    }
    if a.is_array(value)? {
        let items = a.list_from_array_like(value)?;
        return items.into_iter().map(|item| input(a, item, depth - 1)).collect::<Result<_, _>>().map(Input::Array);
    }
    let mut fields = Vec::new();
    for key in a.own_property_keys(object)? {
        let j8::frame::PropertyKey::String(name) = key else { continue };
        if !a.get_own_property(object, key.key())?.is_some_and(|property| property.enumerable) {
            continue;
        }
        let field = a.get_key(value, key.key(), value)?;
        fields.push((String::from(&**name), input(a, field, depth - 1)?));
    }
    Ok(Input::Object(fields))
}

fn immutable(view: j8::BufferRef<'_>) -> bool {
    matches!(&view.buffer().borrow().kind, j8::frame::ObjectKind::ArrayBuffer(data) if data.is_immutable())
}

fn read_buffer<'s, T>(a: &mut Scope<'s, '_>, value: JsValue<'s>, read: impl FnOnce(&[u8]) -> T) -> Result<Option<T>, JsError> {
    let view = <j8::BufferRef as j8::FromJs>::from_js(a, value)?;
    if immutable(view) {
        let j8::Bytes(bytes) = j8::FromJs::from_js(a, value)?;
        Ok(Some(read(&bytes)))
    } else {
        Ok(view.with(a, |bytes| read(bytes)))
    }
}

fn buffer_value<'s>(a: &mut Scope<'s, '_>, buffer: Buffer) -> Result<JsValue<'s>, JsError> {
    use j8::frame::{ElementKind, ObjectData, ObjectKind, ViewData};
    let (count, view) = (buffer.count(), buffer.view);
    let backing = match buffer.store {
        Store::Owned(bytes) => j8::Backing::Owned(bytes),
        Store::External(external) => {
            let (ptr, len, owner) = external.into_parts();
            j8::Backing::External(unsafe { j8::External::from_raw(ptr, len, owner) })
        }
    };
    let array = j8::IntoJs::into_js(j8::ArrayBuffer(backing), a)?;
    let kind = match view {
        View::ArrayBuffer => return Ok(array),
        View::Uint8 => ElementKind::Uint8,
        View::Int32 => ElementKind::Int32,
        View::Uint32 => ElementKind::Uint32,
        View::Float32 => ElementKind::Float32,
        View::Float64 => ElementKind::Float64,
    };
    let Some(buffer) = array.as_object() else { return Ok(JsValue::Undefined) };
    let at = ElementKind::ALL.iter().position(|&k| k == kind).unwrap_or_default();
    let view = ViewData { buffer, offset: 0, length: Some(count) };
    let proto = Some(a.context.typed_protos[at]);
    Ok(ObjectData { kind: ObjectKind::TypedArray(kind, view), proto, ..ObjectData::default() }.alloc(a.mc).into())
}

pub(super) fn to_j8<'s>(a: &mut Scope<'s, '_>, value: Value) -> Result<JsValue<'s>, JsError> {
    Ok(match value {
        Value::Undefined => JsValue::Undefined,
        Value::Null => JsValue::Null,
        Value::Bool(b) => JsValue::Bool(b),
        Value::Number(n) => JsValue::Number(n),
        Value::String(s) => a.string(&s).into(),
        Value::Utf16(units) => a.string_units(&units).into(),
        Value::Buffer(buffer) => buffer_value(a, buffer)?,
        Value::Array(items) => {
            let items = items.into_iter().map(|item| to_j8(a, item)).collect::<Result<Vec<_>, _>>()?;
            a.array(items).into()
        }
        Value::Object(fields) => {
            let object: JsObject<'s> = a.object();
            for (name, item) in fields {
                let item = to_j8(a, item)?;
                a.set_named(object.into(), name, item)?;
            }
            object.into()
        }
        Value::Fields(fields) => {
            let object: JsObject<'s> = a.object();
            for (name, item) in fields {
                let item = to_j8(a, item)?;
                a.set_named(object.into(), &name, item)?;
            }
            object.into()
        }
        Value::Json(value) => j8::IntoJs::into_js(j8::Json(value), a)?,
        Value::Natives(table, values) => {
            let object: JsObject<'s> = a.object();
            install(a, object, table)?;
            set_values(a, object, values)?;
            object.into()
        }
        Value::Later(later) => {
            let off = Off::new(later);
            j8::Glue::spawn(a, async move { j8::Glue::settle(Settled(off.await)) })?
        }
    })
}

pub(super) fn throw(a: &mut Scope<'_, '_>, error: &Error) -> JsError {
    let kind = match error.kind {
        ErrorKind::Error => JsErrorKind::Error,
        ErrorKind::Type => JsErrorKind::Type,
        ErrorKind::Range => JsErrorKind::Range,
    };
    let thrown = a.error(kind, &error.message);
    for (name, value) in error.fields() {
        let set = to_j8(a, value).and_then(|value| a.set_named(thrown.into(), name, value));
        if let Err(e) = set {
            return e;
        }
    }
    a.throw_value(thrown.into())
}

thread_local! {
    static TABLES: RefCell<Vec<&'static Table>> = const { RefCell::new(Vec::new()) };
}

fn native_of(key: f64) -> Option<Native> {
    let key = key as u32;
    TABLES.with(|t| t.borrow().get((key >> 16) as usize).and_then(|table| table.get((key & 0xffff) as usize)).map(|(_, native)| *native))
}

fn dispatch<'s>(a: &mut Scope<'s, '_>, _: JsValue<'s>, args: &[JsValue<'s>]) -> Result<JsValue<'s>, JsError> {
    let key = args.first().and_then(|key| key.as_number()).unwrap_or(f64::NAN);
    let Some(native) = native_of(key) else { return Err(a.throw(JsErrorKind::Type, "libacde: no such native")) };
    let rest = args.get(1..).unwrap_or_default();
    let result = native(&mut J8Args { a: &mut *a, args: rest, held: Vec::new() });
    if a.stop.is_terminating() {
        return Err(JsError::Terminated);
    }
    match result {
        Ok(value) => to_j8(a, value),
        Err(error) => Err(throw(a, &error)),
    }
}

pub(crate) fn set_values<'s>(a: &mut Scope<'s, '_>, target: JsObject<'s>, values: crate::host::binding::Values) -> Result<(), JsError> {
    for (name, value) in values {
        let value = to_j8(a, value)?;
        a.set_named(target.into(), name, value)?;
    }
    Ok(())
}

pub(crate) fn install<'s>(a: &mut Scope<'s, '_>, target: JsObject<'s>, table: &'static Table) -> Result<(), JsError> {
    let id = TABLES.with(|t| {
        let mut tables = t.borrow_mut();
        let found = tables.iter().position(|known| std::ptr::eq(*known, table));
        found.unwrap_or_else(|| {
            tables.push(table);
            tables.len() - 1
        }) as u32
    });
    let holder = a.object();
    let dispatcher = j8::Glue::function(a, holder, "dispatch", dispatch, 0);
    let bind = a.get_named(dispatcher.into(), "bind")?;
    for (index, (name, _)) in table.iter().enumerate() {
        let key = JsValue::Number(f64::from((id << 16) | index as u32));
        let bound = a.call(bind, dispatcher.into(), &[JsValue::Undefined, key])?;
        a.set_named(target.into(), name, bound)?;
    }
    Ok(())
}

pub(super) struct DomNatives;

impl j8::Install for DomNatives {
    fn install_into<'scope>(a: &mut Scope<'scope, '_>, target: JsObject<'scope>) {
        let dom = a.object();
        let installed = install(a, dom, crate::host::dom::natives::DOM).and_then(|()| install(a, dom, crate::host::dom::LOADER));
        if installed.is_err() {
            _ = a.take_exception();
            log::error!("j8: the dom natives could not be installed");
        }
        _ = a.set_named(target.into(), "dom", dom.into());
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Poll, Wake, Waker};

    use super::super::tasks::{Next, Waiting};
    use super::{J8Args, Off};
    use crate::host::binding::{Args, ErrorKind, Executor, Input, Later, Table, Value};

    const MIB: usize = 1 << 20;

    fn native_named(table: &Table, name: &str) -> crate::host::binding::Native {
        table.iter().find(|(named, _)| *named == name).map(|(_, native)| *native).expect("the native is in its table")
    }

    fn with_little_room<R>(f: impl FnOnce(&j8::EventLoop<'_>) -> R) -> R {
        let platform = j8::platform::DefaultPlatform::default();
        j8::EventLoopSet::scope(&platform, std::num::NonZeroUsize::MIN, |set| {
            let runtime = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            runtime.set_heap_limit(std::num::NonZeroUsize::new(64 * MIB), None);
            runtime.set_heap_room(Some(Box::new(|room, want| if want <= 24 * MIB { want } else { room })));
            f(&runtime)
        })
    }

    #[test]
    fn decoding_text_past_the_room_left_is_refused_before_it_is_built() {
        with_little_room(|runtime| {
            let value = |text: &str| runtime.eval(&j8::frame::Source { file: "value.js", text }, j8::frame::ScriptKind::Classic).expect("the value is made");
            let bytes = value("new Uint8Array(16 * 2 ** 20).fill(0x80)");
            let (label, no) = (value("'windows-1252'"), value("false"));
            let decode = native_named(crate::host::encoding::ENCODING, "decode");
            let (decoded, largest) = runtime.enter(|a| {
                let args = [a.local(&bytes), a.local(&label), a.local(&no), a.local(&no)];
                crate::alloc_probe::largest_allocation(|| decode(&mut J8Args { a, args: &args, held: Vec::new() }).map(|_| ()))
            });
            assert_eq!(decoded.map_err(|e| e.kind).err(), Some(ErrorKind::Range), "16 MiB of windows-1252 is up to 48 MiB of text, past the room left");
            assert!(largest < 16 * MIB, "no block for the text was taken: {largest}");
        });
    }

    #[test]
    fn decompressing_past_the_room_left_is_refused_before_it_is_built() {
        use std::io::Write;
        let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        packed.write_all(&vec![0; 64 * MIB]).expect("packs");
        let packed = packed.finish().expect("packs");
        with_little_room(|runtime| {
            let value = |text: &str| runtime.eval(&j8::frame::Source { file: "value.js", text }, j8::frame::ScriptKind::Classic).expect("the value is made");
            let bytes = value(&format!("new Uint8Array({})", packed.len()));
            let (format, no) = (value("'gzip'"), value("false"));
            let table = crate::host::compression::COMPRESSION;
            let (open, push) = (native_named(table, "open"), native_named(table, "push"));
            let (pushed, largest) = runtime.enter(|a| {
                let args = [a.local(&bytes)];
                assert!(J8Args { a, args: &args, held: Vec::new() }.with_bytes_mut(0, &mut |b| b.copy_from_slice(&packed)));
                let args = [a.local(&format), a.local(&no)];
                let id = open(&mut J8Args { a, args: &args, held: Vec::new() }).expect("opens");
                let id = super::to_j8(a, id).expect("a number");
                let args = [id, a.local(&bytes)];
                crate::alloc_probe::largest_allocation(|| push(&mut J8Args { a, args: &args, held: Vec::new() }).map(|_| ()))
            });
            assert_eq!(pushed.map_err(|e| e.kind).err(), Some(ErrorKind::Range), "{} bytes that unpack to 64 MiB, past the room left", packed.len());
            assert!(largest < 32 * MIB, "the unpacked bytes stopped at the room: {largest}");
        });
    }

    #[test]
    fn an_immutable_buffer_view_can_be_read_but_not_borrowed_for_writing() {
        use j8::frame::{ScriptKind, Source};

        let platform = j8::platform::DefaultPlatform::default();
        j8::EventLoopSet::scope(&platform, std::num::NonZeroUsize::MIN, |set| {
            let runtime = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            let view = runtime
                .eval(
                    &Source { file: "immutable-view.js", text: "new DataView(new Uint8Array([1, 2, 3, 4]).buffer.transferToImmutable(), 1, 2)" },
                    ScriptKind::Classic,
                )
                .unwrap();
            runtime.enter(|a| {
                let args = [a.local(&view)];
                let mut native = J8Args { a, args: &args, held: Vec::new() };
                assert!(native.with_bytes(0, &mut |bytes| assert_eq!(bytes, [2, 3])));
                assert!(matches!(native.input(0), Input::Bytes(bytes) if bytes == [2, 3]));
                assert!(!native.with_bytes_mut(0, &mut |_| panic!("immutable buffer was writable")));
            });
        });
    }

    #[test]
    fn natives_read_their_arguments_without_the_page_s_builtins() {
        use j8::frame::{ScriptKind, Source};

        let platform = j8::platform::DefaultPlatform::default();
        j8::EventLoopSet::scope(&platform, std::num::NonZeroUsize::MIN, |set| {
            let runtime = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            let text = r#"
globalThis.seen = [];
const bytes = new Uint8Array([7, 8]);
const look = (name) => function (...args) { seen.push(name); throw new Error(name + ' was called'); };
Object.entries = look('Object.entries');
Object.keys = look('Object.keys');
Array.prototype[Symbol.iterator] = look('Array iterator');
Object.defineProperty(Object.prototype, 'hidden', { get() { seen.push('inherited getter'); return 1; } });
({ key: bytes, list: [1, 'two', { deep: true }] })
"#;
            let value = runtime.eval(&Source { file: "patched.js", text }, ScriptKind::Classic).unwrap();
            runtime.enter(|a| {
                let args = [a.local(&value)];
                let mut native = J8Args { a, args: &args, held: Vec::new() };
                let Input::Object(fields) = native.input(0) else { panic!("an object") };
                let names: Vec<_> = fields.iter().map(|(name, _)| name.as_str()).collect();
                assert_eq!(names, ["key", "list"]);
                assert!(matches!(&fields[0].1, Input::Bytes(bytes) if bytes == &[7, 8]));
                let Input::Array(items) = &fields[1].1 else { panic!("an array") };
                assert!(matches!(items.as_slice(), [Input::Number(n), Input::String(s), Input::Object(deep)] if *n == 1.0 && s == "two" && deep.len() == 1));
            });
            let seen = runtime.eval(&Source { file: "seen.js", text: "seen.join()" }, ScriptKind::Classic).unwrap();
            let seen = runtime.enter(|a| {
                let seen = a.local(&seen);
                a.text_of(seen).map(|text| text.to_string()).unwrap_or_default()
            });
            assert_eq!(seen, "", "the page's replacements ran");
        });
    }

    #[derive(Default)]
    struct Count(AtomicUsize);

    impl Wake for Count {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn a_settled_later_gives_the_waiting_page_an_end_of_task_turn() {
        let count = Arc::new(Count::default());
        let waker = Waker::from(Arc::clone(&count));
        let mut page = Context::from_waker(&waker);
        let mut waiting = Box::pin(Waiting::default());
        assert!(waiting.as_mut().poll(&mut page).is_pending(), "nothing is queued yet");
        let (later, settle) = Later::deferred();
        settle.ok(Value::Undefined);
        let mut off = Box::pin(Off::new(later));
        assert!(off.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_ready(), "the result is there");
        assert_eq!(count.0.load(Ordering::SeqCst), 1, "the page waiting for tasks is woken");
        assert!(matches!(waiting.as_mut().poll(&mut page), Poll::Ready(Next::Idle)), "the page gets the end of its task");
        super::super::tasks::clear();
    }

    struct Refuses(bool);

    impl Executor for Refuses {
        fn submit(&self, job: Box<dyn FnOnce() + Send>) -> bool {
            drop(job);
            self.0
        }
    }

    #[test]
    fn a_later_that_fails_to_run_still_ends_the_task() {
        for taken in [false, true] {
            let count = Arc::new(Count::default());
            let waker = Waker::from(Arc::clone(&count));
            let mut waiting = Box::pin(Waiting::default());
            assert!(waiting.as_mut().poll(&mut Context::from_waker(&waker)).is_pending());
            let later = Later::on(Arc::new(Refuses(taken)), || Ok(Value::Undefined));
            let mut off = Box::pin(Off::new(later));
            assert!(off.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_ready(), "the failure is the result");
            assert_eq!(count.0.load(Ordering::SeqCst), 1, "the page is woken (the executor took the job: {taken})");
            super::super::tasks::clear();
        }
    }
}
