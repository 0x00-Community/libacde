use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use j8::frame::{Error as JsError, ErrorKind as JsErrorKind, IsolateHandle, ObjectKind, Scope, ScriptKind, Source, Value as JsValue};

use super::spawn::{Inbox, Mailbox};
use crate::host::binding::{Callback, Error, ErrorKind, Post, Value};
use crate::host::family::{Branch, Seat};
use crate::host::worker::{HeapShare, WORKER_HEAP, ran_out_of};

const STACK: usize = 8 << 20;

#[derive(Default)]
struct Stop {
    stopping: AtomicBool,
    out_of_memory: AtomicBool,
    isolate: Mutex<Option<IsolateHandle>>,
}

impl Stop {
    fn now(&self, mailbox: &Mailbox) {
        self.stopping.store(true, Ordering::SeqCst);
        if let Ok(isolate) = self.isolate.lock()
            && let Some(isolate) = isolate.as_ref()
        {
            isolate.terminate();
        }
        Inbox::close(mailbox);
    }

    fn stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }
}

struct Entry {
    mailbox: Mailbox,
    stop: Arc<Stop>,
    waiting: Option<String>,
    origin: crate::host::origin::Held,
    branch: Option<Arc<Branch>>,
}

impl Entry {
    fn end(&self) {
        match &self.branch {
            Some(branch) => branch.cut(),
            None => self.stop.now(&self.mailbox),
        }
    }
}

#[derive(Default)]
struct Page {
    workers: HashMap<u32, Entry>,
    queue: VecDeque<u32>,
    awaiting_seat: bool,
    events: Option<Callback>,
    heap: Option<Arc<crate::host::worker::Pool>>,
    heap_mb: Option<usize>,
}

struct Inside {
    id: u32,
    events: Callback,
    mailbox: Mailbox,
    stop: Arc<Stop>,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::default();
    static INSIDE: RefCell<Option<Inside>> = const { RefCell::new(None) };
}

struct Start {
    id: u32,
    name: String,
    mailbox: Mailbox,
    stop: Arc<Stop>,
    events: Callback,
    done: Post,
    resources: Vec<crate::render::Resource>,
    schemes: crate::host::schemes::Shared,
    offscreen: crate::host::dom::offscreen::Parent,
    backend: crate::host::backend::Config,
    threads: Option<Arc<crate::host::web::Threads>>,
    heap: Option<Arc<crate::host::worker::Pool>>,
    heap_mb: Option<usize>,
    origin: crate::host::origin::Held,
    seal: Option<Arc<str>>,
    seat: Option<Seat>,
}

j8::runtime! {
    J8Worker {
        natives: [super::natives::HostNatives, super::tasks::TaskNatives],
    }
}

fn refuse(a: &mut Scope<'_, '_>, message: &str) -> JsError {
    a.throw(JsErrorKind::Error, &format!("DataCloneError: {message}"))
}

fn seal<'s>(a: &mut Scope<'s, '_>, serialized: JsValue<'s>, transfer: JsValue<'s>) -> Result<Vec<u8>, JsError> {
    let items = if transfer.is_nullish() { Vec::new() } else { a.to_list(transfer)? };
    let mut buffers: Vec<JsValue<'s>> = Vec::with_capacity(items.len());
    for (i, item) in items.into_iter().enumerate() {
        let state = item.as_object().and_then(|o| match &o.borrow().kind {
            ObjectKind::ArrayBuffer(b) if b.is_detachable() => Some(b.bytes().is_some()),
            _ => None,
        });
        match state {
            None => return Err(refuse(a, &format!("Value at index {i} does not have a transferable type."))),
            Some(false) => return Err(refuse(a, &format!("ArrayBuffer at index {i} is already detached."))),
            Some(true) if buffers.contains(&item) => return Err(refuse(a, &format!("ArrayBuffer at index {i} is a duplicate of an earlier ArrayBuffer."))),
            Some(true) => buffers.push(item),
        }
    }
    let j8::Bytes(bytes) = j8::FromJs::from_js(a, serialized)?;
    for buffer in buffers {
        drop(<j8::Transfer as j8::FromJs>::from_js(a, buffer)?);
    }
    Ok(bytes)
}

fn arg<'s>(args: &[JsValue<'s>], i: usize) -> JsValue<'s> {
    args.get(i).copied().unwrap_or(JsValue::Undefined)
}

fn post_in<'s>(a: &mut Scope<'s, '_>, _: JsValue<'s>, args: &[JsValue<'s>]) -> Result<JsValue<'s>, JsError> {
    let id = a.to_number(arg(args, 0))?;
    let mailbox = mailbox_of(id as u32);
    let Some(mailbox) = mailbox else { return Ok(JsValue::Undefined) };
    let message = seal(a, arg(args, 1), arg(args, 2))?;
    Inbox::deliver(&mailbox, vec![Value::from("message"), Value::from(message)]);
    Ok(JsValue::Undefined)
}

fn post_out<'s>(a: &mut Scope<'s, '_>, _: JsValue<'s>, args: &[JsValue<'s>]) -> Result<JsValue<'s>, JsError> {
    let Some((id, events)) = INSIDE.with(|i| i.borrow().as_ref().map(|i| (i.id, i.events.clone()))) else { return Ok(JsValue::Undefined) };
    let message = seal(a, arg(args, 0), arg(args, 1))?;
    events.call(vec![Value::from(id), Value::from("message"), Value::from(message)]);
    Ok(JsValue::Undefined)
}

fn spawn(id: u32, name: String) {
    let stop = Arc::new(Stop::default());
    PAGE.with(|p| {
        let mut p = p.borrow_mut();
        let origin = crate::host::origin::current().worker().held();
        p.workers.insert(id, Entry { mailbox: Mailbox::default(), stop, waiting: Some(name), origin, branch: None });
        p.queue.push_back(id);
    });
    start_waiting();
}

type Waiting = (u32, String, Mailbox, Arc<Stop>, Callback, crate::host::origin::Held, Seat);

fn seat_woken() {
    PAGE.with(|p| p.borrow_mut().awaiting_seat = false);
    start_waiting();
}

fn next_waiting() -> Option<Waiting> {
    let ready = PAGE.with(|p| {
        let p = p.borrow();
        p.events.is_some() && !p.awaiting_seat && p.queue.iter().any(|id| p.workers.get(id).is_some_and(|entry| entry.waiting.is_some()))
    });
    if !ready {
        return None;
    }
    let (family, branch) = crate::host::family::current();
    let post = super::tasks::post();
    let Some(seat) = family.seat_or_wake(move || _ = post.post(seat_woken)) else {
        PAGE.with(|p| p.borrow_mut().awaiting_seat = true);
        return None;
    };
    PAGE.with(|p| {
        let mut p = p.borrow_mut();
        let events = p.events.clone()?;
        while let Some(id) = p.queue.pop_front() {
            let Some(entry) = p.workers.get_mut(&id) else { continue };
            let Some(name) = entry.waiting.take() else { continue };
            let (stop, mailbox) = (entry.stop.clone(), entry.mailbox.clone());
            entry.branch = Some(branch.sprout(move || stop.now(&mailbox)));
            return Some((id, name, entry.mailbox.clone(), entry.stop.clone(), events, entry.origin.clone(), seat));
        }
        None
    })
}

fn start_waiting() {
    while let Some((id, name, mailbox, stop, events, origin, seat)) = next_waiting() {
        let label = if name.is_empty() { String::new() } else { format!(":{name}") };
        let start = Start {
            id,
            name: format!("{}/worker-{id}{label}", crate::host::rt::web_name()),
            mailbox,
            stop,
            events,
            done: super::tasks::post(),
            resources: crate::host::dom::resources(),
            schemes: crate::host::schemes::shared(),
            offscreen: crate::host::dom::offscreen::parent(super::tasks::post),
            backend: crate::host::backend::config(),
            threads: super::spawn::threads(),
            heap: PAGE.with(|p| p.borrow().heap.clone()),
            heap_mb: PAGE.with(|p| p.borrow().heap_mb),
            origin,
            seal: Some(crate::host::crypto::scope()),
            seat: Some(seat),
        };
        if let Err(e) = std::thread::Builder::new().name("acde-worker".into()).stack_size(STACK).spawn(move || start.run()) {
            log::error!("worker: {e}");
            finished(id);
        }
    }
}

fn finished(id: u32) {
    PAGE.with(|p| p.borrow_mut().workers.remove(&id));
    start_waiting();
}

fn mailbox_of(id: u32) -> Option<Mailbox> {
    PAGE.with(|p| p.borrow().workers.get(&id).map(|entry| entry.mailbox.clone()))
}

fn load(id: u32, url: String, source: String, module: bool, env: String) {
    let Some((mailbox, origin)) = PAGE.with(|p| p.borrow().workers.get(&id).map(|entry| (entry.mailbox.clone(), entry.origin.clone()))) else { return };
    if url.get(..5).is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:")) {
        let from_app = crate::host::origin::read(&origin).is_from_app();
        crate::host::origin::settle(&origin, crate::host::origin::Origin::opaque(), from_app);
    }
    let payload = Value::Object(vec![("url", url.into()), ("source", source.into()), ("module", module.into()), ("env", env.into())]);
    Inbox::deliver(&mailbox, vec![Value::from("load"), payload]);
}

fn terminate(id: u32) {
    let entry = PAGE.with(|p| {
        let mut p = p.borrow_mut();
        p.queue.retain(|q| *q != id);
        p.workers.remove(&id)
    });
    if let Some(entry) = entry {
        entry.end();
    }
}

pub(super) fn clear() {
    let page = PAGE.with(|p| std::mem::take(&mut *p.borrow_mut()));
    for entry in page.workers.values() {
        entry.end();
    }
}

fn reported(id: u32, message: String, filename: String, line: u32, column: u32) -> Vec<Value> {
    let fields = vec![("message", message.into()), ("filename", filename.into()), ("lineno", line.into()), ("colno", column.into())];
    vec![Value::from(id), Value::from("error"), Value::Object(fields)]
}

crate::host::binding::natives! { PAGE_SIDE:
    "spawn" => fn spawn_native(args) {
        spawn(args.u32(0), args.string(1));
        Ok(Value::Undefined)
    }
    "load" => fn load_native(args) {
        load(args.u32(0), args.string(1), args.string(2), args.bool(3), args.string(4));
        Ok(Value::Undefined)
    }
    "frame" => fn frame_native(args) {
        let (id, time) = (args.u32(0), args.f64(1));
        if let Some(mailbox) = mailbox_of(id) {
            Inbox::deliver(&mailbox, vec![Value::from("frame"), Value::from(time)]);
        }
        Ok(Value::Undefined)
    }
    "terminate" => fn terminate_native(args) {
        terminate(args.u32(0));
        Ok(Value::Undefined)
    }
    "onEvent" => fn on_event_native(args) {
        PAGE.with(|p| p.borrow_mut().events = args.callback(0));
        start_waiting();
        Ok(Value::Undefined)
    }
}

crate::host::binding::natives! { WORKER_SIDE:
    "onEvent" => fn on_inside_event(args) {
        let Some(callback) = args.callback(0) else { return Err(Error::new(ErrorKind::Type, "worker.onEvent: not a function")) };
        if let Some(mailbox) = INSIDE.with(|i| i.borrow().as_ref().map(|i| i.mailbox.clone())) {
            Inbox::listen(&mailbox, callback);
        }
        Ok(Value::Undefined)
    }
    "close" => fn close(args) {
        if let Some((stop, mailbox)) = INSIDE.with(|i| i.borrow().as_ref().map(|i| (i.stop.clone(), i.mailbox.clone()))) {
            stop.stopping.store(true, Ordering::SeqCst);
            Inbox::close(&mailbox);
        }
        Ok(Value::Undefined)
    }
    "wantFrame" => fn want_frame(args) {
        if let Some((id, events)) = INSIDE.with(|i| i.borrow().as_ref().map(|i| (i.id, i.events.clone()))) {
            events.call(vec![Value::from(id), Value::from("animationframe"), Value::Undefined]);
        }
        Ok(Value::Undefined)
    }
    "error" => fn error_out(args) {
        if let Some((id, events)) = INSIDE.with(|i| i.borrow().as_ref().map(|i| (i.id, i.events.clone()))) {
            events.call(reported(id, args.string(0), args.string(1), args.u32(2), args.u32(3)));
        }
        Ok(Value::Undefined)
    }
}

fn install_object<'s>(a: &mut Scope<'s, '_>, name: &str, table: &'static crate::host::binding::Table, post: j8::frame::NativeFn) {
    let natives = j8::Glue::natives(a);
    let object = a.object();
    j8::Glue::function(a, object, "post", post, 2);
    let installed = super::dom::install(a, object, table).and_then(|()| a.set_named(natives.into(), name, object.into()));
    if installed.is_err() {
        _ = a.take_exception();
        log::error!("j8: the {name} natives could not be installed");
    }
}

fn install_table(a: &mut Scope<'_, '_>, name: &str, table: &'static crate::host::binding::Table) {
    let natives = j8::Glue::natives(a);
    let object = a.object();
    if super::dom::install(a, object, table).and_then(|()| a.set_named(natives.into(), name, object.into())).is_err() {
        _ = a.take_exception();
        log::error!("j8: the worker's {name} natives could not be installed");
    }
}

pub(super) fn install(a: &mut Scope<'_, '_>, heap_mb: Option<usize>) {
    let budget = heap_mb.and_then(|_| crate::host::family::current().0.heap().cloned());
    PAGE.with(|p| {
        let mut p = p.borrow_mut();
        p.heap = budget;
        p.heap_mb = heap_mb;
    });
    install_object(a, "workers", PAGE_SIDE, post_in);
}

fn limit_heap(js: &j8::EventLoop<'_>, share: HeapShare, stop: Arc<Stop>, mailbox: Mailbox) {
    let share = Arc::new(share);
    super::join_pool(&share, js);
    let first = NonZeroUsize::new(share.bytes());
    let rooms = share.clone();
    let over = move |current: usize, _initial: usize| {
        share.grow(current).unwrap_or_else(|| {
            stop.out_of_memory.store(true, Ordering::SeqCst);
            stop.now(&mailbox);
            current
        })
    };
    js.set_heap_limit(first, Some(Box::new(over)));
    js.set_heap_room(Some(Box::new(move |held: usize, want: usize| rooms.room(held, want))));
}

impl Start {
    fn run(mut self) {
        let (id, events, done) = (self.id, self.events.clone(), self.done.clone());
        let seat = self.seat.take();
        let threads = self.threads.clone();
        let tid = threads.as_ref().map(|t| t.enter());
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.work()));
        if let (Some(threads), Some(tid)) = (threads, tid) {
            threads.leave(tid);
        }
        let failure = match ran {
            Ok(Ok(())) => None,
            Ok(Err(reason)) => Some(reason),
            Err(_) => Some("the worker stopped: panic on the worker thread".to_owned()),
        };
        if let Some(reason) = failure {
            log::error!("[worker {id}] {reason}");
            events.call(reported(id, reason, String::new(), 0, 0));
        }
        done.post(move || finished(id));
        events.call(vec![Value::from(id), Value::from("exit"), Value::Undefined]);
        drop(seat);
    }

    fn work(self) -> Result<(), String> {
        let Start { id, name, mailbox, stop, events, done: _, resources, schemes, offscreen, backend, threads: _, heap, heap_mb, origin, seal, seat: _ } = self;
        if stop.stopping() {
            return Ok(());
        }
        let share = heap.as_ref().map(|budget| HeapShare::seated(budget, WORKER_HEAP, heap_mb));
        let sources = super::modules::Sources::of(resources.clone());
        let platform = J8Worker::platform(super::modules::WebPlatform::new(sources.clone()));
        j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
            let js = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            if let Ok(mut isolate) = stop.isolate.lock() {
                *isolate = Some(js.handle());
            }
            if let Some(share) = share {
                limit_heap(&js, share, stop.clone(), mailbox.clone());
            }
            let inside = Inside { id, events, mailbox, stop: stop.clone() };
            let ended = stop.clone();
            let sealed = js.enter(move |a| {
                <J8Worker as j8::Host>::install(a);
                super::natives::install_tables(a);
                super::natives::install_assets(a);
                crate::host::rt::name_page(Some(name));
                crate::host::origin::adopt(origin);
                crate::host::crypto::adopt(seal, Some(Arc::new(move || ended.stopping())));
                super::modules::adopt(sources);
                crate::host::dom::adopt_resources(resources);
                crate::host::schemes::adopt_page(schemes);
                crate::host::backend::adopt(backend);
                crate::host::dom::offscreen::adopt(offscreen);
                install_table(a, "backend", crate::host::backend::BACKEND);
                install_table(a, "offscreen", crate::host::dom::offscreen::OFFSCREEN_CANVAS);
                install_table(a, "webgl", crate::host::webgl::WEBGL);
                install_object(a, "worker", WORKER_SIDE, post_out);
                Inbox::adopt(&inside.mailbox);
                INSIDE.with(|i| *i.borrow_mut() = Some(inside));
                super::seal(a)
            });
            let source = crate::host::bundle::source(crate::host::bundle::J8_WORKER_URL).unwrap_or_default();
            let ran =
                sealed.and_then(|()| js.eval(&Source { text: &source, file: crate::host::bundle::J8_WORKER_URL }, ScriptKind::Entry)).and_then(|_| js.run());
            let ended = match ran {
                Ok(()) | Err(JsError::Terminated) => Ok(()),
                Err(_) if stop.stopping() => Ok(()),
                Err(e) => Err(format!("the worker stopped: {e}")),
            };
            js.enter(|_| {
                INSIDE.with(|i| i.borrow_mut().take());
                super::tasks::clear();
                super::modules::clear();
                crate::host::backend::clear();
                crate::host::dom::offscreen::clear();
                crate::host::webgl::clear();
                crate::host::dom::adopt_resources(Vec::new());
                crate::host::origin::clear();
                crate::host::crypto::clear();
                crate::host::rt::name_page(None);
            });
            if stop.out_of_memory.load(Ordering::SeqCst) {
                return Err(ran_out_of("memory"));
            }
            ended
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rejected_transfer_list_leaves_its_buffers_attached() {
        let platform = j8::platform::DefaultPlatform::default();
        j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
            let runtime = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            runtime.enter(|a| {
                j8::Glue::function(a, a.context.global, "seal", |a, _, args| seal(a, arg(args, 0), arg(args, 1)).map(|_| JsValue::Undefined), 2);
            });
            let source = Source {
                file: "worker-transfer.js",
                text: r#"
const data = new Uint8Array([42]);
const valid = new ArrayBuffer(4);
const detached = new ArrayBuffer(4);
detached.transfer();
const immutable = new ArrayBuffer(4).transferToImmutable();
for (const invalid of [immutable, new SharedArrayBuffer(4), detached, valid]) {
    let rejected = false;
    try { seal(data, [valid, invalid]); }
    catch (error) { rejected = error.message.includes('DataCloneError'); }
    if (!rejected || valid.byteLength !== 4) throw new Error('invalid transfer changed the list');
}
seal(data, [valid]);
if (valid.byteLength !== 0 || immutable.byteLength !== 4) throw new Error('incorrect detach');
"#,
            };
            assert!(runtime.eval(&source, ScriptKind::Classic).is_ok(), "{}", super::super::uncaught(&runtime));
        });
    }
}
