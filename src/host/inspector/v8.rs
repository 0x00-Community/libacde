use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

use v8::UniquePtr;
use v8::inspector::{
    Channel, ChannelImpl, StringBuffer, StringView, V8Inspector, V8InspectorClient, V8InspectorClientImpl, V8InspectorClientTrustLevel, V8InspectorSession,
};

use super::remote::{Engine, PAUSE_POLL, Posted, Remote, Sink, released};
use super::{devtools, ignore};
use crate::host::rt;

#[path = "live_edit.rs"]
mod live_edit;
#[path = "live_map.rs"]
mod live_map;
#[path = "page.rs"]
mod page;

pub use page::{install as page_handler, reply as page_reply};

const GROUP: i32 = 1;

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

struct Client {
    isolate: v8::UnsafeRawIsolatePtr,
    context: v8::Global<v8::Context>,
}

impl V8InspectorClientImpl for Client {
    fn run_message_loop_on_pause(&self, context_group_id: i32) {
        if context_group_id == GROUP {
            paused(self.isolate, &self.context);
        }
    }

    fn quit_message_loop_on_pause(&self) {
        STATE.with(|s| s.borrow().as_ref().map(|s| s.pause.quit.set(true)));
    }

    fn ensure_default_context_in_group(&self, context_group_id: i32) -> Option<v8::Local<'_, v8::Context>> {
        if context_group_id != GROUP {
            return None;
        }
        let mut raw = self.isolate;
        let isolate = unsafe { v8::Isolate::ref_from_raw_isolate_ptr_mut(&mut raw) };
        v8::callback_scope!(unsafe scope, isolate);
        let context = v8::Local::new(scope, &self.context);
        Some(unsafe { std::mem::transmute::<v8::Local<'_, v8::Context>, v8::Local<'_, v8::Context>>(context) })
    }
}

#[derive(Default)]
struct Inbox {
    reply: RefCell<Option<String>>,
    scripts: RefCell<HashMap<String, String>>,
    script_urls: RefCell<HashMap<String, String>>,
    script_hashes: RefCell<HashMap<String, String>>,
}

impl Inbox {
    fn remember(&self, text: &str) {
        if !text.contains("\"Debugger.scriptParsed\"") {
            return;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else { return };
        let params = &value["params"];
        if let (Some(url), Some(id)) = (params["url"].as_str(), params["scriptId"].as_str())
            && !url.is_empty()
        {
            self.script_urls.borrow_mut().insert(id.to_owned(), url.to_owned());
            if let Some(hash) = params["hash"].as_str() {
                self.script_hashes.borrow_mut().insert(id.to_owned(), hash.to_owned());
            }
            if params["isModule"].as_bool() == Some(true) {
                self.scripts.borrow_mut().insert(url.to_owned(), id.to_owned());
            }
        }
    }
}

struct Replies(Rc<Inbox>);

impl ChannelImpl for Replies {
    fn send_response(&self, _: i32, mut message: UniquePtr<StringBuffer>) {
        *self.0.reply.borrow_mut() = message.as_mut().map(|m| m.string().to_string());
    }

    fn send_notification(&self, mut message: UniquePtr<StringBuffer>) {
        if let Some(text) = message.as_mut().map(|message| message.string().to_string()) {
            self.0.remember(&text);
        }
    }

    fn flush_protocol_notifications(&self) {}
}

#[derive(Default)]
struct Breakpoints {
    pending: RefCell<HashMap<i32, BreakpointRequest>>,
    anchors: RefCell<HashMap<String, String>>,
    internal: RefCell<Option<serde_json::Value>>,
    discarded: RefCell<Vec<String>>,
    cleaning: Cell<bool>,
}

struct BreakpointRequest {
    script: String,
    anchor: Option<serde_json::Value>,
}

type BreakpointReplies = Rc<Breakpoints>;

struct Forward(Sink, page::Resolving, BreakpointReplies, Rc<Inbox>);

impl ChannelImpl for Forward {
    fn send_response(&self, id: i32, mut message: UniquePtr<StringBuffer>) {
        if let Some(text) = message.as_mut().map(|m| m.string().to_string()) {
            if self.2.cleaning.get() && id == i32::MIN {
                *self.2.internal.borrow_mut() = serde_json::from_str(&text).ok();
                return;
            }
            let original = self.2.pending.borrow_mut().remove(&id);
            let text = original.and_then(|request| breakpoint_reply(&self.2, &text, request)).unwrap_or(text);
            (self.0)(page::resolved(&self.1, text));
        }
    }

    fn send_notification(&self, mut message: UniquePtr<StringBuffer>) {
        if let Some(text) = message.as_mut().map(|m| m.string().to_string()) {
            self.3.remember(&text);
            (self.0)(text);
        }
    }

    fn flush_protocol_notifications(&self) {}
}

struct V8 {
    wake: Sender<rt::Msg>,
    isolate: v8::IsolateHandle,
}

impl Engine for V8 {
    fn wake(&self) {
        _ = self.wake.send(rt::Msg::Task(Box::new(|scope: &mut v8::PinScope| dispatch_posted(scope))));
    }

    fn interrupt(&self) {
        self.isolate.request_interrupt(interrupted, std::ptr::null_mut());
    }
}

struct Session {
    session: V8InspectorSession,
    inbox: Rc<Inbox>,
    calls: Cell<i32>,
    debugging: Cell<bool>,
}

struct ExtraSession {
    session: V8InspectorSession,
    breakpoints: BreakpointReplies,
}

#[derive(Default)]
struct Pause {
    quit: Cell<bool>,
    depth: Cell<u32>,
    stopping: RefCell<Option<Arc<AtomicBool>>>,
}

struct State {
    main: Session,
    pause: Pause,
    extra: RefCell<HashMap<u32, Rc<ExtraSession>>>,
    remote: Remote,
    name: String,
    listed: bool,
    page: page::PageSide,
    inspector: V8Inspector,
}

pub fn wanted() -> bool {
    std::env::var_os("ACDE_PROFILE_DIR").is_some() || dev()
}

fn dev() -> bool {
    crate::runtime::dev_mode()
}

pub fn module_text<'a>(scope: &mut v8::PinScope, url: &str, source: &'a [u8]) -> std::borrow::Cow<'a, [u8]> {
    if !(dev() || cfg!(test) && STATE.with(|state| state.borrow().is_some())) {
        return source.into();
    }
    if crate::host::bundle::is_bundle(url) {
        let Some(map) = ignore::map_url(url, source, || source.iter().filter(|b| **b == b'\n').count() + 1).map(|map| format!("\n//# sourceMappingURL={map}"))
        else {
            return source.into();
        };
        let mut text = Vec::with_capacity(source.len() + map.len());
        text.extend_from_slice(source);
        text.extend_from_slice(map.as_bytes());
        return text.into();
    }
    live_edit::prepare(scope, url, source).map_or_else(|| source.into(), |text| text.into_bytes().into())
}

pub fn start(scope: &mut v8::PinScope, name: &str) {
    if !wanted() {
        return;
    }
    attach(scope, name);
    if dev() {
        if let Some(remote) = remote() {
            devtools::opened(name, remote);
            STATE.with(|s| s.borrow_mut().as_mut().map(|s| s.listed = true));
        }
    }
}

pub(crate) fn attach(scope: &mut v8::PinScope, name: &str) {
    let context = scope.get_current_context();
    let client = Client { isolate: unsafe { scope.as_raw_isolate_ptr() }, context: v8::Global::new(scope, context) };
    let inspector = V8Inspector::create(scope, V8InspectorClient::new(Box::new(client)));
    let aux = serde_json::json!({ "isDefault": true, "type": "default", "frameId": name }).to_string();
    inspector.context_created(context, GROUP, StringView::from(name.as_bytes()), StringView::from(aux.as_bytes()));
    let inbox = Rc::new(Inbox::default());
    let channel = Channel::new(Box::new(Replies(inbox.clone())));
    let session = inspector.connect(GROUP, channel, StringView::empty(), V8InspectorClientTrustLevel::FullyTrusted);
    let main = Session { session, inbox, calls: Cell::new(0), debugging: Cell::new(false) };
    let remote = Remote::new(Arc::new(V8 { wake: rt::current().sender(), isolate: scope.thread_safe_handle() }));
    let (name, listed, pause) = (name.to_owned(), false, Pause::default());
    let state = State { main, pause, extra: Default::default(), remote, name, listed, page: Default::default(), inspector };
    STATE.with(|s| *s.borrow_mut() = Some(state));
}

pub fn remote() -> Option<Remote> {
    STATE.with(|s| s.borrow().as_ref().map(|s| s.remote.clone()))
}

pub fn dispatch_posted(scope: &mut v8::PinScope) {
    let Some(pending) = STATE.with(|s| s.borrow().as_ref().map(|s| s.remote.pending().clone())) else { return };
    while let Some(posted) = pending.pop() {
        match posted {
            Posted::Connect(id, sink) => STATE.with(|s| {
                let s = s.borrow();
                let Some(s) = s.as_ref() else { return };
                s.page.connected(id, sink.clone());
                let breakpoints = BreakpointReplies::default();
                let channel = Channel::new(Box::new(Forward(sink, s.page.resolving(id), breakpoints.clone(), s.main.inbox.clone())));
                let session = s.inspector.connect(GROUP, channel, StringView::empty(), V8InspectorClientTrustLevel::FullyTrusted);
                if s.extra.borrow_mut().insert(id, Rc::new(ExtraSession { session, breakpoints })).is_none() {
                    rt::current().keep_alive(true);
                }
            }),
            Posted::Message(id, message) => {
                if let Some(reply) = live_edit_reply(scope, &message) {
                    let sink = STATE.with(|state| state.borrow().as_ref().and_then(|state| state.page.sink(id)));
                    if let Some(sink) = sink {
                        sink(reply);
                    }
                    continue;
                }
                let session = STATE.with(|s| s.borrow().as_ref().and_then(|s| s.extra.borrow().get(&id).cloned()));
                if let Some(session) = session {
                    remove_anchor(&session, &message);
                    let message = breakpoint_message(&session, &message).unwrap_or(message);
                    session.session.dispatch_protocol_message(StringView::from(message.as_bytes()));
                    clear_discarded_breakpoints(&session);
                }
            }
            Posted::Page(id, message) if page::set_inspected(scope, id, &message) => {}
            Posted::Page(id, message) => match page::rewrite(id, &message) {
                Some(evaluate) => {
                    let session = STATE.with(|s| s.borrow().as_ref().and_then(|s| s.extra.borrow().get(&id).cloned()));
                    if let Some(session) = session {
                        session.session.dispatch_protocol_message(StringView::from(evaluate.as_bytes()));
                    }
                }
                None => page::message(scope, id, &message),
            },
            Posted::ExpectHandler => page::expect_handler(),
            Posted::Disconnect(id) => {
                page::disconnected(scope, id);
                let session = STATE.with(|s| s.borrow().as_ref().and_then(|s| s.extra.borrow_mut().remove(&id)));
                if session.is_some() {
                    rt::current().keep_alive(false);
                }
                drop(session);
            }
        }
    }
}

pub fn stop_when(stopping: Arc<AtomicBool>) {
    STATE.with(|s| s.borrow().as_ref().map(|s| *s.pause.stopping.borrow_mut() = Some(stopping)));
}

fn paused(isolate: v8::UnsafeRawIsolatePtr, context: &v8::Global<v8::Context>) {
    let Some(pending) = STATE.with(|s| {
        let s = s.borrow();
        let s = s.as_ref()?;
        if s.extra.borrow().is_empty() || released() {
            return None;
        }
        s.pause.quit.set(false);
        s.pause.depth.set(s.pause.depth.get() + 1);
        Some(s.remote.pending().clone())
    }) else {
        return;
    };
    let busy = rt::current().busy();
    let was = busy.swap(0, Ordering::Relaxed);
    let resume = || {
        STATE.with(|s| {
            s.borrow().as_ref().is_none_or(|s| {
                let stopping = s.pause.stopping.borrow().as_ref().is_some_and(|f| f.load(Ordering::SeqCst));
                s.pause.quit.get() || stopping || s.extra.borrow().is_empty() || released()
            })
        })
    };
    {
        let mut raw = isolate;
        let isolate = unsafe { v8::Isolate::ref_from_raw_isolate_ptr_mut(&mut raw) };
        v8::scope_with_context!(let scope, isolate, context);
        v8::tc_scope!(let tc, scope);
        while !resume() {
            pending.wait(PAUSE_POLL);
            dispatch_posted(tc);
            if tc.has_terminated() {
                break;
            }
            if let Some(exception) = tc.exception() {
                let text = exception.to_rust_string_lossy(tc);
                log::warn!(target: "acde_host", "[{}] devtools: while paused: {text}", rt::web_name());
                tc.reset();
            }
        }
    }
    STATE.with(|s| s.borrow().as_ref().map(|s| s.pause.depth.set(s.pause.depth.get().saturating_sub(1))));
    if was != 0 {
        busy.store(rt::busy_stamp(), Ordering::Relaxed);
    }
}

unsafe extern "C" fn interrupted(_: v8::UnsafeRawIsolatePtr, _: *mut std::ffi::c_void) {
    let Some(pending) = STATE.with(|s| s.borrow().as_ref().map(|s| s.remote.pending().clone())) else { return };
    for (id, text) in pending.take_pauses() {
        let session = STATE.with(|s| s.borrow().as_ref().and_then(|s| s.extra.borrow().get(&id).cloned()));
        if let Some(session) = session {
            session.session.dispatch_protocol_message(StringView::from(text.as_bytes()));
        }
    }
}

pub fn send(method: &str, params: &str) -> Option<String> {
    STATE.with(|s| {
        let s = s.borrow();
        let s = &s.as_ref()?.main;
        let id = s.calls.get() + 1;
        s.calls.set(id);
        let message = format!(r#"{{"id":{id},"method":"{method}","params":{params}}}"#);
        s.session.dispatch_protocol_message(StringView::from(message.as_bytes()));
        s.inbox.reply.borrow_mut().take()
    })
}

pub fn stop() {
    let state = STATE.with(|s| s.borrow_mut().take());
    if let Some(state) = state {
        if state.listed {
            devtools::closed(&state.name);
        }
        state.extra.borrow_mut().clear();
        drop(state);
    }
}

pub fn inspected() -> bool {
    dev() && STATE.with(|s| s.borrow().is_some())
}

pub fn thrown(scope: &mut v8::PinScope, exception: v8::Local<v8::Value>) {
    if !dev() {
        return;
    }
    let stack = v8::Exception::get_stack_trace(scope, exception);
    let context = scope.get_current_context();
    STATE.with(|s| {
        let s = s.borrow();
        let Some(s) = s.as_ref() else { return };
        let message = "Uncaught";
        let trace = s.inspector.create_stack_trace(stack);
        s.inspector.exception_thrown(context, StringView::from(message.as_bytes()), exception, StringView::empty(), StringView::empty(), 0, 0, trace, 0);
    });
}

fn debugging() {
    let first = STATE.with(|s| s.borrow().as_ref().is_some_and(|s| !s.main.debugging.replace(true)));
    if first {
        send("Debugger.enable", "{}");
        send("Debugger.setSkipAllPauses", r#"{"skip":true}"#);
    }
}

fn script_url(script_id: &str) -> Option<String> {
    STATE.with(|state| {
        let state = state.borrow();
        let scripts = state.as_ref()?.main.inbox.scripts.borrow();
        scripts.iter().find(|(_, id)| id.as_str() == script_id).map(|(url, _)| url.clone())
    })
}

fn breakpoint_message(session: &ExtraSession, message: &str) -> Option<String> {
    use serde_json::{Value, json};

    if !message.contains("Debugger.setBreakpoint") {
        return None;
    }
    let request: Value = serde_json::from_str(message).ok()?;
    if request["method"] != "Debugger.setBreakpoint" {
        return None;
    }
    let id = i32::try_from(request["id"].as_i64()?).ok()?;
    let params = &request["params"];
    let location = &params["location"];
    let script_id = location["scriptId"].as_str()?;
    let line = location["lineNumber"].as_u64()?;
    let column = location["columnNumber"].as_u64().unwrap_or(0);
    let condition = params["condition"].as_str().unwrap_or_default();
    let mut anchor = None;
    let address = if let Some(url) = script_url(script_id) {
        if location.get("columnNumber").is_some() || !live_edit::is_editable(&url) {
            return None;
        }
        anchor = original_breakpoint(session, &url, script_id, line, condition);
        let mut pattern = String::from("^");
        for letter in url.chars() {
            if ".^$*+?()[]{}|\\".contains(letter) {
                pattern.push('\\');
            }
            pattern.push(letter);
        }
        pattern.push_str("$(?:)");
        ("urlRegex", pattern)
    } else {
        let hash = STATE.with(|state| {
            let state = state.borrow();
            let inbox = &state.as_ref()?.main.inbox;
            let editable = inbox.script_urls.borrow().get(script_id).is_some_and(|url| live_edit::is_editable(url));
            editable.then(|| inbox.script_hashes.borrow().get(script_id).cloned()).flatten()
        })?;
        ("scriptHash", hash)
    };
    session.breakpoints.pending.borrow_mut().insert(id, BreakpointRequest { script: script_id.into(), anchor });
    let mut params = json!({ "lineNumber": line, "columnNumber": column, "condition": condition });
    params[address.0] = Value::String(address.1);
    Some(json!({ "id": id, "method": "Debugger.setBreakpointByUrl", "params": params }).to_string())
}

fn original_breakpoint(session: &ExtraSession, url: &str, script: &str, line: u64, condition: &str) -> Option<serde_json::Value> {
    use serde_json::json;

    let possible = internal_breakpoint(
        session,
        "Debugger.getPossibleBreakpoints",
        json!({"start":{"scriptId":script,"lineNumber":line,"columnNumber":0},"end":{"scriptId":script,"lineNumber":line.checked_add(1)?,"columnNumber":0}}),
    )?;
    let locations = possible["result"]["locations"].as_array()?;
    let mut candidates = locations.iter().filter(|location| {
        let Some((line_in_script, column)) = location["lineNumber"].as_u64().zip(location["columnNumber"].as_u64()) else { return false };
        live_edit::source_position(url, line_in_script as u32, column as u32).is_some_and(|(source_line, _)| u64::from(source_line) == line)
    });
    let location = candidates.clone().find(|location| location.get("type").is_none()).or_else(|| candidates.next())?;
    internal_breakpoint(session, "Debugger.setBreakpoint", json!({"location":location,"condition":condition})).and_then(|reply| reply.get("result").cloned())
}

fn breakpoint_reply(pending: &BreakpointReplies, text: &str, request: BreakpointRequest) -> Option<String> {
    use serde_json::{Value, json};

    let mut reply: Value = serde_json::from_str(text).ok()?;
    let Some(result) = reply["result"].as_object_mut() else {
        return request.anchor.map(|anchor| json!({"id":reply["id"],"result":anchor}).to_string());
    };
    let locations = result.remove("locations")?;
    let location = locations.as_array()?.iter().find(|location| location["scriptId"] == request.script).or_else(|| locations.as_array()?.first());
    let id = result.get("breakpointId").and_then(Value::as_str).map(str::to_owned);
    if let Some(anchor) = request.anchor {
        if let (Some(id), Some(native)) = (id, anchor["breakpointId"].as_str()) {
            if location == Some(&anchor["actualLocation"]) {
                pending.discarded.borrow_mut().push(native.to_owned());
            } else {
                pending.anchors.borrow_mut().insert(id, native.to_owned());
            }
            result.insert("actualLocation".into(), anchor["actualLocation"].clone());
        }
    } else if let Some(location) = location {
        result.insert("actualLocation".into(), location.clone());
    } else {
        if let Some(id) = id {
            pending.discarded.borrow_mut().push(id);
        }
        reply = json!({"id": reply["id"], "error": {"code": -32000, "message": "Could not resolve breakpoint"}});
    }
    Some(reply.to_string())
}

fn internal_breakpoint(session: &ExtraSession, method: &str, params: serde_json::Value) -> Option<serde_json::Value> {
    let pending = &session.breakpoints;
    let request = serde_json::json!({"id": i32::MIN, "method": method, "params": params}).to_string();
    pending.cleaning.set(true);
    session.session.dispatch_protocol_message(StringView::from(request.as_bytes()));
    pending.cleaning.set(false);
    pending.internal.borrow_mut().take()
}

fn remove_anchor(session: &ExtraSession, message: &str) {
    if message.contains("Debugger.removeBreakpoint")
        && let Ok(request) = serde_json::from_str::<serde_json::Value>(message)
        && request["method"] == "Debugger.removeBreakpoint"
        && let Some(id) = request["params"]["breakpointId"].as_str()
    {
        let native = session.breakpoints.anchors.borrow_mut().remove(id);
        if let Some(native) = native {
            internal_breakpoint(session, "Debugger.removeBreakpoint", serde_json::json!({"breakpointId":native}));
        }
    }
}

fn clear_discarded_breakpoints(session: &ExtraSession) {
    let discarded = std::mem::take(&mut *session.breakpoints.discarded.borrow_mut());
    for breakpoint in discarded {
        internal_breakpoint(session, "Debugger.removeBreakpoint", serde_json::json!({"breakpointId":breakpoint}));
    }
}

fn has_active_generator(url: &str, lookup: &str, changed: &[usize]) -> Result<bool, String> {
    use serde_json::{Value, json};

    const GROUP: &str = "acde-live-edit-generators";
    fn result(method: &str, params: Value) -> Option<Value> {
        let reply: Value = serde_json::from_str(&send(method, &params.to_string())?).ok()?;
        reply.get("result").cloned()
    }

    let call = format!("{lookup}Body={lookup}({},", serde_json::to_string(url).unwrap());
    let delegate = format!("* {lookup}Generator");
    debugging();
    let active = (|| {
        for expression in ["Object.getPrototypeOf((function*(){}).prototype)", "Object.getPrototypeOf((async function*(){}).prototype)"] {
            let proto = result("Runtime.evaluate", json!({"expression": expression, "objectGroup": GROUP, "silent": true, "throwOnSideEffect": true}))?;
            let prototype = proto["result"]["objectId"].as_str()?;
            let objects = result("Runtime.queryObjects", json!({"prototypeObjectId": prototype, "objectGroup": GROUP}))?;
            let array = objects["objects"]["objectId"].as_str()?;
            let properties = result("Runtime.getProperties", json!({"objectId": array, "ownProperties": true}))?;
            for property in properties["result"].as_array()? {
                let value = &property["value"];
                if value["subtype"] != "generator" {
                    continue;
                }
                let object_id = value["objectId"].as_str()?;
                let properties = result("Runtime.getProperties", json!({"objectId": object_id, "ownProperties": true}))?;
                let Some(properties) = properties["internalProperties"].as_array() else { continue };
                let internal = |name| properties.iter().find(|item| item["name"] == name).map(|item| &item["value"]["value"]);
                if internal("[[GeneratorState]]") == Some(&Value::String("closed".to_owned())) {
                    continue;
                }
                let Some(script) = internal("[[GeneratorLocation]]").and_then(|location| location["scriptId"].as_str()) else { continue };
                let same_module = STATE.with(|state| {
                    state.borrow().as_ref().is_some_and(|state| state.main.inbox.script_urls.borrow().get(script).is_some_and(|source_url| source_url == url))
                });
                if same_module {
                    let description =
                        properties.iter().find(|item| item["name"] == "[[GeneratorFunction]]").and_then(|item| item["value"]["description"].as_str());
                    let site = description.and_then(|description| {
                        description
                            .split_once(&delegate)
                            .and_then(|(_, tail)| tail.split('(').next())
                            .or_else(|| description.split_once(&call).and_then(|(_, tail)| tail.split(',').next()))
                            .and_then(|index| index.parse::<usize>().ok())
                    });
                    if site.is_none_or(|site| changed.contains(&site)) {
                        return Some(true);
                    }
                }
            }
        }
        Some(false)
    })();
    send("Runtime.releaseObjectGroup", &json!({"objectGroup": GROUP}).to_string());
    active.ok_or_else(|| "cannot inspect live generator state".into())
}

fn live_edit_reply(scope: &mut v8::PinScope, message: &str) -> Option<String> {
    use serde_json::{Value, json};

    if !message.contains("Debugger.setScriptSource") && !message.contains("Debugger.getScriptSource") {
        return None;
    }
    let request: Value = serde_json::from_str(message).ok()?;
    let method = request["method"].as_str()?;
    let params = &request["params"];
    let script_id = params["scriptId"].as_str()?;
    let url = script_url(script_id)?;
    let result = match method {
        "Debugger.getScriptSource" => json!({ "scriptSource": live_edit::source(&url)? }),
        "Debugger.setScriptSource" => {
            crate::host::modules::produce_owed(scope);
            match live_edit_checked(scope, &url, params["scriptSource"].as_str()?, params["dryRun"].as_bool().unwrap_or(false)) {
                Ok(()) => json!({ "status": "Ok" }),
                Err(error) if matches!(error.as_str(), "BlockedByActiveFunction" | "BlockedByActiveGenerator" | "BlockedByTopLevelEsModuleChange") => {
                    json!({ "status": error })
                }
                Err(error) if error.starts_with("compile error:") => json!({ "status": "CompileError", "exceptionDetails": {
                    "exceptionId": 0, "text": error, "lineNumber": 0, "columnNumber": 0, "scriptId": script_id
                } }),
                Err(error) => return Some(json!({ "id": request["id"], "error": { "code": -32000, "message": error } }).to_string()),
            }
        }
        _ => return None,
    };
    Some(json!({ "id": request["id"], "result": result }).to_string())
}

pub fn live_edit(scope: &mut v8::PinScope, url: &str, source: &str) -> Result<(), String> {
    live_edit_checked(scope, url, source, false)
}

fn live_edit_checked(scope: &mut v8::PinScope, url: &str, source: &str, dry_run: bool) -> Result<(), String> {
    if !STATE.with(|state| state.borrow().is_some()) {
        return Err("not under acde dev".into());
    }
    if STATE.with(|state| state.borrow().as_ref().is_some_and(|state| state.pause.depth.get() > 0)) {
        return Err("BlockedByActiveFunction".into());
    }
    let stack = v8::StackTrace::current_stack_trace(scope, 1024);
    if let Some(stack) = stack {
        for offset in 0..stack.get_frame_count() {
            if stack
                .get_frame(scope, offset)
                .and_then(|frame| frame.get_script_name_or_source_url(scope))
                .is_some_and(|name| name.to_rust_string_lossy(scope) == url)
            {
                return Err("BlockedByActiveFunction".into());
            }
        }
    }
    live_edit::edit(scope, url, source, dry_run)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    #[test]
    fn a_second_session_evaluates_and_hears_the_console_from_another_thread() {
        let mut runtime = rt::Runtime::new(None, "inspected", std::sync::Arc::new(crate::host::platform::Headless));
        runtime.task(|scope| attach(scope, "inspected"));
        let remote = remote().expect("an inspector");
        let (tx, rx) = channel::<String>();
        let tx = Mutex::new(tx);
        let session = remote.connect(Arc::new(move |text| _ = tx.lock().unwrap().send(text)));
        let posting = remote.clone();
        let started = Instant::now();
        let poster = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            posting.send(session, r#"{"id":1,"method":"Runtime.enable","params":{}}"#.into());
            let evaluate = r#"{"id":2,"method":"Runtime.evaluate","params":{"expression":"console.log('from devtools'); 6 * 7"}}"#;
            posting.send(session, evaluate.into());
            Instant::now()
        });
        let messages = RefCell::new(Vec::<serde_json::Value>::new());
        let heard = |messages: &[serde_json::Value]| {
            let console = messages.iter().any(|m| m["method"] == "Runtime.consoleAPICalled" && m["params"]["args"][0]["value"] == "from devtools");
            (console, messages.iter().find(|m| m["id"] == 2).cloned())
        };
        runtime.lp.keep_alive(true);
        runtime.lp.delay(Duration::from_secs(10), |_: &mut v8::PinScope| {});
        let deadline = started + Duration::from_secs(10);
        runtime.run_until(|| {
            let mut messages = messages.borrow_mut();
            messages.extend(rx.try_iter().map(|text| serde_json::from_str::<serde_json::Value>(&text).expect("json")));
            let (console, answer) = heard(&messages);
            (console && answer.is_some()) || Instant::now() > deadline
        });
        let messages = messages.into_inner();
        let (console, answer) = heard(&messages);
        let posted = poster.join().expect("poster");
        assert!(console, "console event delivered: {messages:?}");
        let created = messages.iter().find(|m| m["method"] == "Runtime.executionContextCreated").expect("a context");
        assert_eq!(created["params"]["context"]["auxData"], serde_json::json!({"isDefault": true, "type": "default", "frameId": "inspected"}));
        assert_eq!(answer.expect("evaluate answered")["result"]["result"]["value"], 42);
        assert!(posted.elapsed() < Duration::from_secs(2), "an idle page answers promptly");
        let main = runtime.task(|_| send("Runtime.evaluate", r#"{"expression":"1 + 1"}"#));
        assert!(main.is_some_and(|reply| reply.contains("\"value\":2")), "the main session still works");
        remote.disconnect(session);
        runtime.task(|scope| dispatch_posted(scope));
        assert!(STATE.with(|s| s.borrow().as_ref().is_some_and(|s| s.extra.borrow().is_empty())), "the second session is gone");
        runtime.lp.keep_alive(false);
        stop();
    }

    #[test]
    fn set_inspected_node_makes_the_node_the_console_dollar_zero() {
        let mut runtime = rt::Runtime::new(None, "dollar", std::sync::Arc::new(crate::host::platform::Headless));
        runtime.task(|scope| {
            attach(scope, "dollar");
            let source = "globalThis.marker = {tag: 'node 5'}; globalThis[Symbol.for('acde.devtools.node')] = (id) => (id === 5 ? marker : undefined)";
            let code = v8::String::new(scope, source).unwrap();
            v8::Script::compile(scope, code, None).unwrap().run(scope).unwrap();
        });
        let remote = remote().expect("an inspector");
        let (tx, rx) = channel::<String>();
        let tx = Mutex::new(tx);
        let session = remote.connect(Arc::new(move |text| _ = tx.lock().unwrap().send(text)));
        remote.page(session, r#"{"id":1,"method":"DOM.setInspectedNode","params":{"nodeId":5},"sessionId":"s"}"#.into());
        remote.page(session, r#"{"id":2,"method":"DOM.setInspectedNode","params":{"nodeId":6}}"#.into());
        remote.send(session, r#"{"id":4,"method":"Runtime.enable","params":{}}"#.into());
        let evaluate = r#"{"id":3,"method":"Runtime.evaluate","params":{"expression":"$0 === marker","includeCommandLineAPI":true}}"#;
        remote.send(session, evaluate.into());
        runtime.task(|scope| dispatch_posted(scope));
        let replies: Vec<serde_json::Value> = rx.try_iter().map(|text| serde_json::from_str(&text).expect("json")).collect();
        let by_id = |id: i64| replies.iter().find(|m| m["id"] == id).cloned().unwrap_or_else(|| panic!("reply {id}: {replies:?}"));
        assert_eq!(by_id(1), serde_json::json!({"id": 1, "result": {}, "sessionId": "s"}));
        assert_eq!(by_id(2)["error"]["code"], -32000);
        assert_eq!(by_id(3)["result"]["result"]["value"], true, "$0 is the inspected node");
        remote.disconnect(session);
        runtime.task(|scope| dispatch_posted(scope));
        stop();
    }

    fn run(scope: &mut v8::PinScope, code: &str) -> Option<String> {
        let code = v8::String::new(scope, code)?;
        let value = v8::Script::compile(scope, code, None)?.run(scope)?;
        Some(value.to_rust_string_lossy(scope))
    }

    fn client(remote: &Remote) -> (u32, std::sync::mpsc::Receiver<serde_json::Value>) {
        let (tx, rx) = channel::<serde_json::Value>();
        let tx = Mutex::new(tx);
        let session = remote.connect(Arc::new(move |text| _ = tx.lock().unwrap().send(serde_json::from_str(&text).expect("json"))));
        (session, rx)
    }

    fn next(rx: &std::sync::mpsc::Receiver<serde_json::Value>, wanted: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let message = rx.recv_timeout(left).expect("the message in time");
            if wanted(&message) {
                return message;
            }
        }
    }

    #[test]
    fn a_debugger_statement_pauses_until_devtools_resumes_and_answers_while_paused() {
        let mut runtime = rt::Runtime::new(None, "pausing", std::sync::Arc::new(crate::host::platform::Headless));
        runtime.task(|scope| attach(scope, "pausing"));
        send("Debugger.enable", "{}");
        send("Debugger.setSkipAllPauses", r#"{"skip":true}"#);
        let remote = remote().expect("an inspector");
        let (session, rx) = client(&remote);
        remote.send(session, r#"{"id":1,"method":"Debugger.enable","params":{}}"#.into());
        runtime.task(|scope| dispatch_posted(scope));
        let driving = remote.clone();
        let driver = std::thread::spawn(move || {
            let paused = next(&rx, |m| m["method"] == "Debugger.paused");
            let frame = paused["params"]["callFrames"][0]["callFrameId"].as_str().expect("a frame").to_owned();
            let evaluate =
                serde_json::json!({"id": 2, "method": "Debugger.evaluateOnCallFrame", "params": {"callFrameId": frame, "expression": "local + ' 中文'"}});
            driving.send(session, evaluate.to_string());
            let local = next(&rx, |m| m["id"] == 2)["result"]["result"]["value"].clone();
            driving.send(session, r#"{"id":3,"method":"Debugger.stepOver","params":{}}"#.into());
            let stepped = next(&rx, |m| m["method"] == "Debugger.paused")["params"]["callFrames"][0]["location"]["lineNumber"].clone();
            driving.send(session, r#"{"id":4,"method":"Debugger.resume","params":{}}"#.into());
            next(&rx, |m| m["method"] == "Debugger.resumed");
            (local, stepped)
        });
        let after = runtime
            .task(|scope| run(scope, "(function () {\n  const local = 'here'\n  debugger\n  globalThis.after = local + '!'\n  return globalThis.after\n})()"));
        let (local, stepped) = driver.join().expect("driver");
        assert_eq!(local, "here 中文", "evaluated in the paused frame");
        assert_eq!(stepped, 3, "step over stopped on the next line");
        assert_eq!(after.as_deref(), Some("here!"), "the page ran on after resume");
        remote.disconnect(session);
        runtime.task(|scope| dispatch_posted(scope));
        stop();
    }

    #[test]
    fn a_debugger_statement_without_a_client_does_not_pause() {
        let mut runtime = rt::Runtime::new(None, "unwatched", std::sync::Arc::new(crate::host::platform::Headless));
        runtime.task(|scope| attach(scope, "unwatched"));
        send("Debugger.enable", "{}");
        send("Debugger.setSkipAllPauses", r#"{"skip":true}"#);
        let started = Instant::now();
        let value = runtime.task(|scope| run(scope, "debugger; 'ran'"));
        assert_eq!(value.as_deref(), Some("ran"));
        assert!(started.elapsed() < Duration::from_secs(1));
        stop();
    }

    #[test]
    fn stopping_the_page_ends_a_pause() {
        let mut runtime = rt::Runtime::new(None, "closing", std::sync::Arc::new(crate::host::platform::Headless));
        runtime.task(|scope| attach(scope, "closing"));
        let stopping = Arc::new(AtomicBool::new(false));
        stop_when(stopping.clone());
        let remote = remote().expect("an inspector");
        let (session, rx) = client(&remote);
        remote.send(session, r#"{"id":1,"method":"Debugger.enable","params":{}}"#.into());
        runtime.task(|scope| dispatch_posted(scope));
        let isolate = runtime.isolate.thread_safe_handle();
        let closer = std::thread::spawn(move || {
            next(&rx, |m| m["method"] == "Debugger.paused");
            stopping.store(true, Ordering::SeqCst);
            isolate.terminate_execution();
        });
        let started = Instant::now();
        let value = runtime.task(|scope| run(scope, "debugger; 'not reached'"));
        closer.join().expect("closer");
        assert_eq!(value, None, "the page script was terminated");
        assert!(started.elapsed() < Duration::from_secs(5), "the pause ended");
        remote.disconnect(session);
        stop();
    }

    #[test]
    fn detaching_the_last_client_ends_a_pause() {
        let mut runtime = rt::Runtime::new(None, "detaching", std::sync::Arc::new(crate::host::platform::Headless));
        runtime.task(|scope| attach(scope, "detaching"));
        let remote = remote().expect("an inspector");
        let (session, rx) = client(&remote);
        remote.send(session, r#"{"id":1,"method":"Debugger.enable","params":{}}"#.into());
        runtime.task(|scope| dispatch_posted(scope));
        let leaving = remote.clone();
        let leaver = std::thread::spawn(move || {
            next(&rx, |m| m["method"] == "Debugger.paused");
            leaving.disconnect(session);
        });
        let value = runtime.task(|scope| run(scope, "debugger; 'went on'"));
        leaver.join().expect("leaver");
        assert_eq!(value.as_deref(), Some("went on"));
        stop();
    }

    #[test]
    fn debugger_pause_interrupts_a_busy_loop() {
        let mut runtime = rt::Runtime::new(None, "spinning", std::sync::Arc::new(crate::host::platform::Headless));
        runtime.task(|scope| attach(scope, "spinning"));
        let remote = remote().expect("an inspector");
        let (session, rx) = client(&remote);
        remote.send(session, r#"{"id":1,"method":"Debugger.enable","params":{}}"#.into());
        runtime.task(|scope| dispatch_posted(scope));
        let driving = remote.clone();
        let driver = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            driving.send(session, r#"{"id":2,"method":"Debugger.pause","params":{}}"#.into());
            let paused = next(&rx, |m| m["method"] == "Debugger.paused");
            let frame = paused["params"]["callFrames"][0]["callFrameId"].as_str().expect("a frame").to_owned();
            let stop = serde_json::json!({"id": 3, "method": "Debugger.evaluateOnCallFrame", "params": {"callFrameId": frame, "expression": "spin = false"}});
            driving.send(session, stop.to_string());
            next(&rx, |m| m["id"] == 3);
            driving.send(session, r#"{"id":4,"method":"Debugger.resume","params":{}}"#.into());
        });
        let value = runtime.task(|scope| run(scope, "var spin = true; let turns = 0; while (spin) turns++; 'stopped'"));
        driver.join().expect("driver");
        assert_eq!(value.as_deref(), Some("stopped"), "the loop was paused, changed and resumed");
        remote.disconnect(session);
        runtime.task(|scope| dispatch_posted(scope));
        stop();
    }

    #[test]
    fn a_console_evaluation_that_hits_debugger_pauses_and_a_disconnect_ends_it() {
        let mut runtime = rt::Runtime::new(None, "console", std::sync::Arc::new(crate::host::platform::Headless));
        runtime.task(|scope| attach(scope, "console"));
        let remote = remote().expect("an inspector");
        let (session, rx) = client(&remote);
        remote.send(session, r#"{"id":1,"method":"Debugger.enable","params":{}}"#.into());
        remote.send(session, r#"{"id":2,"method":"Runtime.evaluate","params":{"expression":"debugger; 1"}}"#.into());
        let (other, other_rx) = client(&remote);
        remote.send(other, r#"{"id":1,"method":"Runtime.enable","params":{}}"#.into());
        let leaving = remote.clone();
        let leaver = std::thread::spawn(move || {
            next(&rx, |m| m["method"] == "Debugger.paused");
            leaving.send(other, r#"{"id":2,"method":"Runtime.evaluate","params":{"expression":"'answered while paused'"}}"#.into());
            let answered = next(&other_rx, |m| m["id"] == 2)["result"]["result"]["value"].clone();
            leaving.disconnect(session);
            leaving.disconnect(other);
            answered
        });
        let started = Instant::now();
        runtime.task(|scope| dispatch_posted(scope));
        let answered = leaver.join().expect("leaver");
        assert_eq!(answered, "answered while paused");
        assert!(started.elapsed() < Duration::from_secs(5), "the pause ended when its client left");
        runtime.task(|scope| dispatch_posted(scope));
        assert!(STATE.with(|s| s.borrow().as_ref().is_some_and(|s| s.extra.borrow().is_empty())), "both sessions are gone");
        stop();
    }
}
