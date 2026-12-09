mod console;
mod objects;
pub(crate) mod page;

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use j8::executor::{Action, BreakpointId, Debugger, Executor, Interrupter, PauseOnExceptions, Paused, Reason, ScopeKind};
use j8::frame::{CallSite, CodeKind, Error as JsError, IsolateHandle, Scope, ScopeGlobal, Value as JsValue, ValueBrand};
use serde_json::{Value, json};

use super::live_edit;
use super::remote::{Engine, PAUSE_POLL, Posted, Remote, Sink, released};
use objects::{BACKTRACE, Objects};

const CONTEXT: u32 = 1;
const NOT_FOUND: i64 = -32601;
const FAILED: i64 = -32000;
const SOURCE_MAP: &str = "//# sourceMappingURL=";

type Answer = Result<Value, (i64, String)>;

struct Session {
    sink: Sink,
    runtime: bool,
    debugger: bool,
    inspected: VecDeque<ScopeGlobal<'static, ValueBrand>>,
}

struct Script {
    url: String,
    source: String,
}

struct State {
    remote: Remote,
    isolate: IsolateHandle,
    name: String,
    sessions: BTreeMap<u32, Session>,
    objects: Objects,
    page: page::Page,
    scripts: Vec<Script>,
    skip: bool,
    inactive: bool,
    pausing: bool,
    action: Option<Action>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.borrow_mut().as_mut().map(f))
}

#[derive(Default)]
struct Ring {
    rung: bool,
    closed: bool,
}

#[derive(Default)]
pub(crate) struct Bell {
    ring: Mutex<Ring>,
    changed: Condvar,
}

impl Bell {
    pub(crate) fn new() -> Arc<Self> {
        Arc::default()
    }

    fn lock(&self) -> MutexGuard<'_, Ring> {
        self.ring.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, f: impl FnOnce(&mut Ring)) {
        f(&mut self.lock());
        self.changed.notify_all();
    }

    pub(crate) fn close(&self) {
        self.set(|r| r.closed = true);
    }

    pub(crate) fn forward(&self, interrupter: &Interrupter<'_>) {
        let mut ring = self.lock();
        loop {
            ring = self.changed.wait_while(ring, |r| !r.rung && !r.closed).unwrap_or_else(PoisonError::into_inner);
            if ring.closed {
                return;
            }
            ring.rung = false;
            interrupter.interrupt(dispatch);
        }
    }
}

impl Engine for Bell {
    fn wake(&self) {
        self.set(|r| r.rung = true);
    }

    fn interrupt(&self) {
        self.wake();
    }
}

pub(crate) struct Hook;

impl Debugger for Hook {
    fn paused(&self, p: &mut Paused<'_, '_, '_, '_>) -> Action {
        paused(p)
    }
}

pub(crate) fn start(a: &mut Scope<'_, '_>, name: &str, bell: Arc<Bell>, isolate: IsolateHandle) {
    if console::install(a).is_err() {
        let _ = a.take_exception();
        log::warn!("j8: could not install the DevTools console");
    }
    let remote = Remote::new(bell);
    let state = State {
        remote: remote.clone(),
        isolate,
        name: name.to_owned(),
        sessions: BTreeMap::new(),
        objects: Objects::default(),
        page: page::Page::default(),
        scripts: Vec::new(),
        skip: false,
        inactive: false,
        pausing: false,
        action: None,
    };
    STATE.with(|s| *s.borrow_mut() = Some(state));
    super::devtools::opened(name, remote);
}

pub(crate) fn inspected() -> bool {
    with(|_| ()).is_some()
}

pub(crate) fn stop() {
    live_edit::clear();
    if let Some(state) = STATE.with(|s| s.borrow_mut().take()) {
        super::devtools::closed(&state.name);
    }
}

pub(crate) fn editable_module(name: &str) -> Option<Vec<String>> {
    if name != live_edit::SPECIFIER || with(|_| ()).is_none() {
        return None;
    }
    Some(vec!["body".to_owned(), "apply".to_owned()])
}

pub(crate) fn editable_export<'s>(a: &mut Scope<'s, '_>, path: &str, name: &str) -> Option<Result<JsValue<'s>, JsError>> {
    if path != live_edit::SPECIFIER {
        return None;
    }
    let made = match name {
        "body" => a.context.named_native(a.mc, live_edit::body_j8, "body", 3),
        "apply" => a.context.named_native(a.mc, live_edit::apply_j8, "apply", 3),
        _ => return Some(Err(a.throw(j8::frame::ErrorKind::Type, &format!("{path} has no export '{name}'")))),
    };
    Some(Ok(made.into()))
}

pub(crate) fn prepare(url: &str, source: &str) -> Option<String> {
    if with(|_| ()).is_none() || !url.starts_with("http://acde.local/") {
        return None;
    }
    live_edit::prepare_j8(url, source.as_bytes())
}

pub(crate) fn script(url: &str, source: &str) {
    with(|s| {
        s.scripts.push(Script { url: url.to_owned(), source: source.to_owned() });
        let event = parsed(s, s.scripts.len() - 1);
        s.sessions.values().filter(|x| x.debugger).for_each(|x| send(x, "Debugger.scriptParsed", &event));
    });
}

fn parsed(s: &State, index: usize) -> Value {
    let script = &s.scripts[index];
    let lines = script.source.lines().count();
    let map = super::ignore::map_url(&script.url, script.source.as_bytes(), || lines).or_else(|| source_map(&script.source)).unwrap_or_default();
    let end = script.source.rsplit('\n').next().map_or(0, |l| l.encode_utf16().count());
    json!({
        "scriptId": (index + 1).to_string(), "url": script.url, "startLine": 0, "startColumn": 0,
        "endLine": lines.saturating_sub(1), "endColumn": end, "executionContextId": CONTEXT, "hash": "", "isModule": true,
        "sourceMapURL": map,
    })
}

fn source_map(source: &str) -> Option<String> {
    let at = source.rfind(SOURCE_MAP)? + SOURCE_MAP.len();
    source[at..].split_whitespace().next().map(str::to_owned)
}

fn script_id(s: &State, url: &str) -> String {
    s.scripts.iter().position(|x| x.url == url).map_or_else(|| String::from("0"), |i| (i + 1).to_string())
}

fn send(session: &Session, method: &str, params: &Value) {
    (session.sink)(json!({"method": method, "params": params}).to_string());
}

fn broadcast(s: &State, method: &str, params: &Value) {
    s.sessions.values().filter(|x| x.debugger).for_each(|x| send(x, method, params));
}

enum Target<'t, 'r, 's, 'x, 'p> {
    Running(&'t Executor<'p>, &'t mut Scope<'s, 'x>),
    Paused(&'t mut Paused<'r, 's, 'x, 'p>),
}

impl<'s, 'x, 'p> Target<'_, '_, 's, 'x, 'p> {
    fn executor(&self) -> &Executor<'p> {
        match self {
            Self::Running(exe, _) => exe,
            Self::Paused(p) => p.executor(),
        }
    }

    fn scope(&mut self) -> &mut Scope<'s, 'x> {
        match self {
            Self::Running(_, a) => a,
            Self::Paused(p) => &mut *p.scope,
        }
    }

    fn shared(&self) -> (&Executor<'p>, &Scope<'s, 'x>) {
        match self {
            Self::Running(exe, a) => (exe, a),
            Self::Paused(p) => (p.executor(), &*p.scope),
        }
    }
}

fn dispatch(exe: &Executor<'_>, a: &mut Scope<'_, '_>) {
    if with(|s| s.pausing).unwrap_or(true) {
        return;
    }
    drain(&mut Target::Running(exe, a));
}

fn drain(target: &mut Target<'_, '_, '_, '_, '_>) {
    let Some(pending) = with(|s| s.remote.pending().clone()) else { return };
    while let Some(posted) = pending.pop() {
        handle(target, posted);
    }
}

fn handle(target: &mut Target<'_, '_, '_, '_, '_>, posted: Posted) {
    match posted {
        Posted::Connect(id, sink) => _ = with(|s| s.sessions.insert(id, Session { sink, runtime: false, debugger: false, inspected: VecDeque::new() })),
        Posted::Message(id, text) => message(target, id, &text),
        Posted::Page(id, text) => page_message(target, id, text),
        Posted::ExpectHandler => page::expect(target.scope()),
        Posted::Disconnect(id) => {
            with(|s| {
                s.sessions.remove(&id);
                if s.sessions.is_empty() {
                    s.objects.clear();
                }
            });
            page::disconnected(target.scope(), id);
        }
    }
}

fn page_message(target: &mut Target<'_, '_, '_, '_, '_>, session: u32, text: String) {
    use super::cdp_page;
    let Ok(request) = serde_json::from_str::<Value>(&text) else { return };
    if request["method"] == "DOM.setInspectedNode" {
        let reply = response(target, session, &request);
        with(|s| s.sessions.get(&session).map(|x| (x.sink)(reply.to_string())));
        return;
    }
    if let Some((kind, call)) = cdp_page::rewritten(&request) {
        let sink = with(|state| state.sessions.get(&session).map(|session| session.sink.clone())).flatten();
        if let Some(sink) = sink {
            let id = request["id"].to_string();
            let reply = response(target, session, &call).to_string();
            sink(cdp_page::resolved(reply, |reply_id| (reply_id == id).then(|| (kind, request.get("sessionId").cloned()))));
        }
        return;
    }
    page::message(target.scope(), session, text);
}

fn message(target: &mut Target<'_, '_, '_, '_, '_>, session: u32, text: &str) {
    let Ok(request) = serde_json::from_str::<Value>(text) else { return };
    let reply = response(target, session, &request);
    with(|s| s.sessions.get(&session).map(|x| (x.sink)(reply.to_string())));
}

fn response(target: &mut Target<'_, '_, '_, '_, '_>, session: u32, request: &Value) -> Value {
    let method = request["method"].as_str().unwrap_or_default();
    let answer = answer(target, session, method, &request["params"]);
    let mut reply = match answer {
        Ok(result) => json!({"id": request["id"], "result": result}),
        Err((code, message)) => json!({"id": request["id"], "error": {"code": code, "message": message}}),
    };
    if let Some(id) = request.get("sessionId") {
        reply["sessionId"] = id.clone();
    }
    reply
}

fn answer(target: &mut Target<'_, '_, '_, '_, '_>, session: u32, method: &str, params: &Value) -> Answer {
    let text = |key: &str| params[key].as_str().unwrap_or_default();
    match method {
        "Runtime.enable" => enable_runtime(session),
        "Debugger.enable" => enable_debugger(session),
        "Runtime.disable" | "Debugger.disable" => {
            with(|s| s.sessions.get_mut(&session).map(|x| if method == "Runtime.disable" { x.runtime = false } else { x.debugger = false }));
            Ok(json!({}))
        }
        "Debugger.setBreakpointByUrl" => set_breakpoint(target, params),
        "Debugger.removeBreakpoint" => {
            if let Ok(id) = text("breakpointId").parse() {
                target.executor().clear_breakpoint(BreakpointId(id));
            }
            Ok(json!({}))
        }
        "Debugger.setPauseOnExceptions" => {
            let mode = match text("state") {
                "uncaught" => PauseOnExceptions::Uncaught,
                "caught" | "all" => PauseOnExceptions::All,
                _ => PauseOnExceptions::None,
            };
            target.executor().pause_on_exceptions(mode);
            Ok(json!({}))
        }
        "Debugger.setSkipAllPauses" => flag(|s| s.skip = params["skip"].as_bool().unwrap_or(false)),
        "Debugger.setBreakpointsActive" => flag(|s| s.inactive = !params["active"].as_bool().unwrap_or(true)),
        "Debugger.pause" => {
            target.executor().pause();
            Ok(json!({}))
        }
        "Debugger.resume" => step(Action::Continue),
        "Debugger.stepInto" => step(Action::StepInto),
        "Debugger.stepOver" => step(Action::StepOver),
        "Debugger.stepOut" => step(Action::StepOut),
        "Debugger.getScriptSource" => {
            let script = with(|s| {
                text("scriptId")
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| s.scripts.get(i.checked_sub(1)?))
                    .map(|x| live_edit::source(&x.url).unwrap_or_else(|| x.source.clone()))
            })
            .flatten();
            let source = script;
            source.map(|source| json!({"scriptSource": source})).ok_or((FAILED, String::from("No script for id")))
        }
        "Debugger.setScriptSource" => {
            let id = text("scriptId");
            let url = with(|s| id.parse::<usize>().ok().and_then(|i| s.scripts.get(i.checked_sub(1)?)).map(|script| script.url.clone()))
                .flatten()
                .ok_or((FAILED, "No script for id".into()))?;
            change_script(target, &url, id, text("scriptSource"), params["dryRun"].as_bool().unwrap_or(false))
        }
        "Debugger.evaluateOnCallFrame" => match target {
            Target::Paused(p) => {
                let frame = text("callFrameId").parse().unwrap_or(usize::MAX);
                let r = p.evaluate(frame, text("expression"));
                Ok(evaluated(p.scope, r, params))
            }
            Target::Running(..) => Err((FAILED, String::from("Can only perform operation while paused."))),
        },
        "DOM.setInspectedNode" => set_inspected_node(target.scope(), session, params),
        "Runtime.evaluate" => {
            let a = target.scope();
            let r = evaluate(a, session, text("expression"), params["includeCommandLineAPI"].as_bool().unwrap_or(false));
            Ok(evaluated(a, r, params))
        }
        "Runtime.callFunctionOn" => call_function_on(target.scope(), params),
        "Runtime.getProperties" => {
            let a = target.scope();
            let (own, accessors, group) =
                (params["ownProperties"].as_bool().unwrap_or(false), params["accessorPropertiesOnly"].as_bool().unwrap_or(false), None);
            with(|s| s.objects.properties(a, text("objectId"), own, accessors, group))
                .flatten()
                .ok_or((FAILED, String::from("Could not find object with given id")))
        }
        "Runtime.releaseObject" => flag(|s| s.objects.release(text("objectId"))),
        "Runtime.releaseObjectGroup" => flag(|s| s.objects.release_group(text("objectGroup"))),
        "Runtime.runIfWaitingForDebugger"
        | "Runtime.addBinding"
        | "Debugger.setAsyncCallStackDepth"
        | "Debugger.setBlackboxPatterns"
        | "Debugger.setBlackboxExecutionContexts" => Ok(json!({})),
        _ => Err((NOT_FOUND, format!("'{method}' wasn't found"))),
    }
}

fn set_inspected_node(a: &mut Scope<'_, '_>, session: u32, params: &Value) -> Answer {
    let id = params["nodeId"].as_u64().or_else(|| params["backendNodeId"].as_u64());
    let missing = || (FAILED, String::from("No node with given id found"));
    let id = id.filter(|id| *id < (1 << 53)).ok_or_else(missing)?;
    let source = format!("globalThis[Symbol.for('acde.devtools.node')]?.({id})");
    let found = match a.eval_code(&source, CodeKind::Eval) {
        Ok(value) if value.as_object().is_some() => value,
        Err(_) => {
            _ = a.take_exception();
            return Err(missing());
        }
        _ => return Err(missing()),
    };
    with(|s| {
        s.sessions.get_mut(&session).map(|s| {
            s.inspected.truncate(4);
            s.inspected.push_front(a.global(found));
        })
    })
    .flatten()
    .ok_or_else(missing)?;
    Ok(json!({}))
}

fn evaluate<'s>(a: &mut Scope<'s, '_>, session: u32, expression: &str, include: bool) -> Result<JsValue<'s>, JsError> {
    if !include {
        return a.eval_code(expression, CodeKind::Eval);
    }
    let selected = with(|s| {
        let session = s.sessions.get(&session)?;
        let mut values = session.inspected.iter();
        let first = a.local(values.next()?);
        let [second, third, fourth, fifth] = std::array::from_fn(|_| values.next().map_or(JsValue::Undefined, |node| a.local(node)));
        Some([first, second, third, fourth, fifth])
    })
    .flatten();
    let Some([first, second, third, fourth, fifth]) = selected else {
        return a.eval_code(expression, CodeKind::Eval);
    };
    let evaluate = a.eval_code("(function ($0, $1, $2, $3, $4) { return eval(arguments[5]); })", CodeKind::Eval)?;
    let code = a.string(expression);
    a.call(evaluate, JsValue::Undefined, &[first, second, third, fourth, fifth, code.into()])
}

fn flag(f: impl FnOnce(&mut State)) -> Answer {
    with(f);
    Ok(json!({}))
}

fn step(action: Action) -> Answer {
    flag(|s| {
        if s.pausing {
            s.action = Some(action);
        }
    })
}

fn enable_runtime(session: u32) -> Answer {
    with(|s| {
        let context = json!({"context": {
            "id": CONTEXT, "origin": "", "name": s.name, "uniqueId": s.name,
            "auxData": {"isDefault": true, "type": "default", "frameId": s.name},
        }});
        if let Some(x) = s.sessions.get_mut(&session) {
            x.runtime = true;
            send(x, "Runtime.executionContextCreated", &context);
        }
    });
    Ok(json!({}))
}

fn enable_debugger(session: u32) -> Answer {
    with(|s| {
        let events: Vec<Value> = (0..s.scripts.len()).map(|i| parsed(s, i)).collect();
        if let Some(x) = s.sessions.get_mut(&session) {
            x.debugger = true;
            events.iter().for_each(|e| send(x, "Debugger.scriptParsed", e));
        }
    });
    Ok(json!({"debuggerId": "j8"}))
}

fn change_script(target: &mut Target<'_, '_, '_, '_, '_>, url: &str, id: &str, source: &str, dry_run: bool) -> Answer {
    if matches!(target, Target::Paused(_)) || target.scope().stack_trace(1024).iter().any(|site| site.script.as_ref() == url) {
        return Ok(json!({ "status": "BlockedByActiveFunction" }));
    }
    match live_edit::edit_j8(url, source, dry_run) {
        Ok(()) => Ok(json!({ "status": "Ok" })),
        Err(error) if error == "BlockedByTopLevelEsModuleChange" => Ok(json!({ "status": error })),
        Err(error) if error.starts_with("compile error:") => Ok(json!({ "status": "CompileError", "exceptionDetails": {
            "exceptionId": 0, "text": error, "lineNumber": 0, "columnNumber": 0, "scriptId": id
        } })),
        Err(error) => Err((FAILED, error)),
    }
}

fn set_breakpoint(target: &mut Target<'_, '_, '_, '_, '_>, params: &Value) -> Answer {
    let Some(url) = params["url"].as_str() else { return Err((FAILED, String::from("Either url or urlRegex must be specified."))) };
    let line = params["lineNumber"].as_u64().and_then(|l| u32::try_from(l + 1).ok()).unwrap_or(1);
    let column = params["columnNumber"].as_u64().and_then(|c| u32::try_from(c + 1).ok()).unwrap_or(0);
    let (exe, a) = target.shared();
    let Some(bp) = exe.set_breakpoint(a, url, line, column) else { return Err((FAILED, String::from("No debugger"))) };
    let locations: Vec<Value> = bp.location.iter().filter_map(|at| with(|s| location(s, at))).collect();
    Ok(json!({"breakpointId": bp.id.0.to_string(), "locations": locations}))
}

fn location(s: &State, at: &CallSite) -> Value {
    json!({"scriptId": script_id(s, &at.script), "lineNumber": at.line.saturating_sub(1), "columnNumber": at.column.saturating_sub(1)})
}

fn evaluated<'s>(a: &mut Scope<'s, '_>, r: Result<JsValue<'s>, JsError>, params: &Value) -> Value {
    let by_value = params["returnByValue"].as_bool().unwrap_or(false);
    let group = params["objectGroup"].as_str();
    match r {
        Ok(v) => json!({"result": with(|s| s.objects.remote(a, v, group, by_value)).unwrap_or_default()}),
        Err(JsError::Exception) => {
            let v = a.take_exception();
            let fallback = a.describe(v);
            let text = a.get_named(v, "message").ok().and_then(|message| message.as_string()).map_or(fallback, |message| String::from(&**message));
            let exception = with(|s| s.objects.remote(a, v, group, false)).unwrap_or_default();
            json!({"result": exception, "exceptionDetails": {"exceptionId": 1, "text": text, "lineNumber": 0, "columnNumber": 0, "exception": exception}})
        }
        Err(e) => json!({"result": {"type": "undefined"}, "exceptionDetails": {"exceptionId": 1, "text": e.to_string(), "lineNumber": 0, "columnNumber": 0}}),
    }
}

fn call_function_on(a: &mut Scope<'_, '_>, params: &Value) -> Answer {
    let declaration = params["functionDeclaration"].as_str().unwrap_or_default();
    let this = params["objectId"].as_str().and_then(|id| with(|s| s.objects.value(a, id)).flatten()).unwrap_or(JsValue::Undefined);
    let mut args = Vec::new();
    for arg in params["arguments"].as_array().into_iter().flatten() {
        args.push(argument(a, arg)?);
    }
    let r = a.eval_code(&format!("({declaration})"), CodeKind::Eval).and_then(|f| a.call(f, this, &args));
    Ok(evaluated(a, r, params))
}

fn argument<'s>(a: &mut Scope<'s, '_>, arg: &Value) -> Result<JsValue<'s>, (i64, String)> {
    if let Some(id) = arg["objectId"].as_str() {
        return with(|s| s.objects.value(a, id)).flatten().ok_or((FAILED, String::from("Could not find object with given id")));
    }
    let text = match (&arg["unserializableValue"], &arg["value"]) {
        (Value::String(u), _) => u.clone(),
        (_, Value::Null) if arg.get("value").is_none() => return Ok(JsValue::Undefined),
        (_, v) => v.to_string(),
    };
    a.eval_code(&format!("({text})"), CodeKind::Eval).map_err(|e| (FAILED, e.to_string()))
}

fn paused(p: &mut Paused<'_, '_, '_, '_>) -> Action {
    let breakpoint = matches!(p.reason(), Reason::Breakpoint(_));
    let Some(pending) = with(|s| {
        let listening = s.sessions.values().any(|x| x.debugger);
        (listening && !s.skip && !(breakpoint && s.inactive) && !released()).then(|| {
            s.pausing = true;
            s.action = None;
            s.remote.pending().clone()
        })
    })
    .flatten() else {
        return Action::Continue;
    };
    let event = paused_event(p);
    with(|s| broadcast(s, "Debugger.paused", &event));
    let action = loop {
        let next = with(|s| {
            s.action.take().or_else(|| (!s.sessions.values().any(|x| x.debugger) || released() || s.isolate.is_terminating()).then_some(Action::Continue))
        })
        .flatten();
        if let Some(action) = next {
            break action;
        }
        pending.wait(PAUSE_POLL);
        let mut target = Target::Paused(&mut *p);
        while let Some(posted) = pending.pop() {
            handle(&mut target, posted);
        }
    };
    with(|s| {
        s.pausing = false;
        s.objects.release_group(BACKTRACE);
        broadcast(s, "Debugger.resumed", &json!({}));
    });
    action
}

fn paused_event(p: &mut Paused<'_, '_, '_, '_>) -> Value {
    let sites = p.frames();
    let mut frames = Vec::with_capacity(sites.len());
    for (i, site) in sites.iter().enumerate() {
        let scopes = p.scopes(i);
        let this = p.this(i).unwrap_or(JsValue::Undefined);
        let a = &mut *p.scope;
        let chain: Vec<Value> = scopes
            .into_iter()
            .map(|view| {
                let object = match view.object {
                    Some(o) => with(|s| s.objects.remote(a, o, Some(BACKTRACE), false)),
                    None => with(|s| s.objects.scope(a, view.variables, BACKTRACE)),
                };
                json!({"type": scope_type(view.kind), "object": object.unwrap_or_default()})
            })
            .collect();
        let this = with(|s| s.objects.remote(a, this, Some(BACKTRACE), false)).unwrap_or_default();
        let location = with(|s| location(s, site)).unwrap_or_default();
        frames.push(json!({
            "callFrameId": i.to_string(), "functionName": &*site.function, "location": location, "url": &*site.script,
            "scopeChain": chain, "this": this,
        }));
    }
    let mut event = json!({"callFrames": frames, "reason": "other", "hitBreakpoints": []});
    match p.reason().clone() {
        Reason::Breakpoint(ids) => event["hitBreakpoints"] = json!(ids.iter().map(|id| id.0.to_string()).collect::<Vec<_>>()),
        Reason::Exception { value, uncaught } => {
            let a = &mut *p.scope;
            let mut data = with(|s| s.objects.remote(a, value, Some(BACKTRACE), false)).unwrap_or_default();
            data["uncaught"] = uncaught.into();
            event["reason"] = "exception".into();
            event["data"] = data;
        }
        Reason::Step | Reason::Pause | Reason::Statement => {}
    }
    event
}

fn scope_type(kind: ScopeKind) -> &'static str {
    match kind {
        ScopeKind::Local => "local",
        ScopeKind::Closure => "closure",
        ScopeKind::Block => "block",
        ScopeKind::Catch => "catch",
        ScopeKind::With => "with",
        ScopeKind::Script => "script",
        ScopeKind::Eval => "eval",
        ScopeKind::Module => "module",
        ScopeKind::Global => "global",
    }
}

#[cfg(test)]
pub(crate) fn remote() -> Option<Remote> {
    with(|s| s.remote.clone())
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    use j8::frame::{ScriptKind, Source};
    use serde_json::{Value, json};

    use super::Hook;

    const WAIT: Duration = Duration::from_secs(10);
    const LIB: &str = "function f(a, b) {\n  const sum = a + b;\n  return sum;\n}\n";

    struct Client {
        remote: super::Remote,
        session: u32,
        inbox: Receiver<Value>,
        events: std::collections::VecDeque<Value>,
        next: u64,
    }

    impl Client {
        fn call(&mut self, method: &str, params: Value) -> Value {
            self.next += 1;
            let id = self.next;
            self.remote.send(self.session, json!({"id": id, "method": method, "params": params}).to_string());
            loop {
                let m = self.inbox.recv_timeout(WAIT).expect("an answer");
                if m["id"] == id {
                    return m;
                }
                self.events.push_back(m);
            }
        }

        fn event(&mut self, method: &str) -> Value {
            if let Some(at) = self.events.iter().position(|m| m["method"] == method) {
                return self.events.remove(at).unwrap()["params"].clone();
            }
            loop {
                let m = self.inbox.recv_timeout(WAIT).expect("an event");
                if m["method"] == method {
                    return m["params"].clone();
                }
            }
        }
    }

    impl Drop for Client {
        fn drop(&mut self) {
            self.remote.disconnect(self.session);
        }
    }

    struct Closing<'b>(&'b super::Bell);

    impl Drop for Closing<'_> {
        fn drop(&mut self) {
            self.0.close();
        }
    }

    fn with_debugger(test: impl FnOnce(&j8::executor::EventLoop<'_>, Client)) {
        let platform = j8::platform::DefaultPlatform::default();
        let hook = Hook;
        j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
            let js = set.spawn(j8::executor::Executor::default().with_debugger(&hook), &j8::builtins::Builtins);
            let bell = super::Bell::new();
            let interrupter = js.interrupter();
            std::thread::scope(|threads| {
                let _closing = Closing(&bell);
                threads.spawn(|| bell.forward(&interrupter));
                let isolate = js.handle();
                let remote = js.enter(|a| {
                    super::start(a, "paused-test", std::sync::Arc::clone(&bell), isolate);
                    super::remote().unwrap()
                });
                let (tx, inbox) = channel();
                let session = remote.connect(std::sync::Arc::new(move |text: String| _ = tx.send(serde_json::from_str(&text).unwrap())));
                let client = Client { remote, session, inbox, events: Default::default(), next: 0 };
                test(&js, client);
                js.enter(|_| super::stop());
            });
        });
    }

    #[test]
    fn a_debugger_statement_without_a_client_does_not_pause() {
        with_debugger(|js, client| {
            drop(client);
            let start = std::time::Instant::now();
            let answer = js.eval(&Source { text: "debugger; 42", file: "unwatched.js" }, ScriptKind::Classic).unwrap();
            assert_eq!(js.enter(|a| a.local(&answer).as_number()), Some(42.0));
            assert!(start.elapsed() < Duration::from_secs(1));
        });
    }

    #[test]
    fn stopping_the_page_ends_a_pause() {
        with_debugger(|js, mut client| {
            client.call("Debugger.enable", json!({}));
            let ticket = js.submit(&Source { text: "debugger; while (true) {}", file: "closing.js" }, ScriptKind::Classic);
            client.event("Debugger.paused");
            js.handle().terminate();
            let start = std::time::Instant::now();
            assert!(matches!(js.wait(ticket), Err(j8::frame::Error::Terminated)));
            assert!(start.elapsed() < Duration::from_secs(5), "the page was stopped while still attached");
        });
    }

    #[test]
    fn detaching_the_last_client_ends_a_pause() {
        with_debugger(|js, mut client| {
            client.call("Debugger.enable", json!({}));
            let ticket = js.submit(&Source { text: "debugger; 42", file: "detach.js" }, ScriptKind::Classic);
            client.event("Debugger.paused");
            drop(client);
            let answer = js.wait(ticket).expect("the script continued");
            assert_eq!(js.enter(|a| a.local(&answer).as_number()), Some(42.0));
        });
    }

    #[test]
    fn debugger_pause_interrupts_a_busy_loop() {
        with_debugger(|js, mut client| {
            client.call("Debugger.enable", json!({}));
            let ticket = js.submit(&Source { text: "var spin = true; let turns = 0; while (spin) turns++; turns", file: "spin.js" }, ScriptKind::Classic);
            std::thread::sleep(Duration::from_millis(100));
            client.call("Debugger.pause", json!({}));
            let pause = client.event("Debugger.paused");
            let frame = pause["callFrames"][0]["callFrameId"].as_str().unwrap();
            let result = client.call("Debugger.evaluateOnCallFrame", json!({"callFrameId": frame, "expression": "spin = false"}));
            assert_eq!(result["result"]["result"]["value"], false, "{result}");
            client.call("Debugger.resume", json!({}));
            let answer = js.wait(ticket).expect("the script continued");
            assert!(js.enter(|a| a.local(&answer).as_number()).unwrap() > 0.0, "the loop was executing when paused");
        });
    }

    #[test]
    fn a_breakpoint_pauses_and_the_frame_can_be_inspected() {
        let platform = j8::platform::DefaultPlatform::default();
        let hook = Hook;
        let answer = j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
            let js = set.spawn(j8::executor::Executor::default().with_debugger(&hook), &j8::builtins::Builtins);
            let bell = super::Bell::new();
            let closing = Closing(&bell);
            let interrupter = js.interrupter();
            std::thread::scope(|threads| {
                threads.spawn(|| bell.forward(&interrupter));
                let isolate = js.handle();
                let remote = js.enter(|a| {
                    super::start(a, "test#1", std::sync::Arc::clone(&bell), isolate);
                    super::script("lib.js", LIB);
                    super::remote()
                });
                let remote = remote.expect("started");
                let (tx, inbox) = channel();
                let session = remote.connect(std::sync::Arc::new(move |text: String| _ = tx.send(serde_json::from_str::<Value>(&text).expect("json"))));
                let mut client = Client { remote, session, inbox, events: Default::default(), next: 0 };
                client.call("Runtime.enable", json!({}));
                assert_eq!(client.call("Debugger.enable", json!({}))["result"]["debuggerId"], "j8");
                js.eval(&Source { text: LIB, file: "lib.js" }, ScriptKind::Classic).expect("loads");
                let bp = client.call("Debugger.setBreakpointByUrl", json!({"url": "lib.js", "lineNumber": 2}));
                assert_eq!(bp["result"]["locations"][0]["lineNumber"], 2, "{bp}");
                let ticket = js.submit(&Source { text: "f(20, 22);\n", file: "call.js" }, ScriptKind::Classic);
                let paused = client.event("Debugger.paused");
                let top = &paused["callFrames"][0];
                assert_eq!(top["functionName"], "f", "{paused}");
                assert_eq!(top["location"]["lineNumber"], 2);
                assert_eq!(paused["hitBreakpoints"][0], bp["result"]["breakpointId"]);
                let sum = client.call("Debugger.evaluateOnCallFrame", json!({"callFrameId": "0", "expression": "a + b"}));
                assert_eq!(sum["result"]["result"]["value"], 42, "{sum}");
                let local = top["scopeChain"][0]["object"]["objectId"].as_str().expect("a scope object").to_owned();
                let props = client.call("Runtime.getProperties", json!({"objectId": local}));
                let names: Vec<&str> = props["result"]["result"].as_array().expect("properties").iter().filter_map(|p| p["name"].as_str()).collect();
                assert_eq!(names, ["a", "b", "sum"], "{props}");
                client.call("Debugger.resume", json!({}));
                client.event("Debugger.resumed");
                let g = js.wait(ticket).expect("runs");
                let answer = js.enter(|a| {
                    let v = a.local(&g);
                    a.describe(v)
                });
                js.enter(|_| super::stop());
                drop(client);
                drop(closing);
                answer
            })
        });
        assert_eq!(answer, "42");
    }

    #[test]
    fn an_edit_updates_the_existing_callback_and_keeps_its_captured_state() {
        use j8::frame::{Error, ModuleLoad, ModuleLookup, Platform, Pool, Scope, Task};

        const URL: &str = "http://acde.local/closure.mjs";
        const ORIGINAL: &str = "let n = 0; globalThis.callback = () => ++n;";
        const REVISED: &str = "let n = 0; globalThis.callback = () => (n += 2);";
        const NEXT: &str = "let n = 0; globalThis.callback = () => (n += 4);";
        struct Module;
        impl Pool for Module {
            fn threads(&self) -> usize {
                1
            }
            fn run(&self, jobs: Vec<Task<'_>>) {
                for job in jobs {
                    job();
                }
            }
        }
        impl Platform for Module {
            fn now(&self) -> Duration {
                Duration::ZERO
            }
            fn print(&self, _line: &str) {}
            fn load_module_with_cache(&self, a: &mut Scope<'_, '_>, referrer: &str, specifier: &str, _cached: &ModuleLookup<'_>) -> Result<ModuleLoad, Error> {
                let exports = super::editable_module(specifier).ok_or_else(|| a.module_not_found(referrer, specifier))?;
                Ok(ModuleLoad::Host { path: specifier.to_owned(), exports })
            }
            fn host_module<'s>(&self, a: &mut Scope<'s, '_>, path: &str, name: &str) -> Result<j8::frame::Value<'s>, Error> {
                super::editable_export(a, path, name).unwrap_or_else(|| Err(a.module_not_found("", path)))
            }
        }
        let platform = Module;
        let hook = Hook;
        j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
            let js = set.spawn(j8::executor::Executor::default().with_debugger(&hook), &j8::builtins::Builtins);
            let bell = super::Bell::new();
            let closing = Closing(&bell);
            let interrupter = js.interrupter();
            std::thread::scope(|threads| {
                threads.spawn(|| bell.forward(&interrupter));
                let isolate = js.handle();
                let (remote, instrumented) = js.enter(|a| {
                    super::start(a, "live-edit#1", std::sync::Arc::clone(&bell), isolate);
                    super::script(URL, ORIGINAL);
                    (super::remote().unwrap(), super::prepare(URL, ORIGINAL).expect("editable"))
                });
                js.eval(&Source { text: &instrumented, file: URL }, ScriptKind::Module).unwrap();
                let (tx, inbox) = channel();
                let session = remote.connect(std::sync::Arc::new(move |text| _ = tx.send(serde_json::from_str(&text).unwrap())));
                let mut client = Client { remote, session, inbox, events: Default::default(), next: 0 };
                client.call("Debugger.enable", json!({}));
                let script = client.event("Debugger.scriptParsed");
                let id = script["scriptId"].as_str().unwrap();
                let evaluate = |client: &mut Client| {
                    let answer = client.call("Runtime.evaluate", json!({"expression": "callback()"}));
                    assert!(answer["result"]["exceptionDetails"].is_null(), "{answer}");
                    answer["result"]["result"]["value"].clone()
                };
                assert_eq!(evaluate(&mut client), 1);
                let edit = |client: &mut Client, source: &str, dry_run| {
                    client.call("Debugger.setScriptSource", json!({"scriptId":id, "scriptSource":source, "dryRun":dry_run}))
                };
                assert_eq!(edit(&mut client, REVISED, false)["result"]["status"], "Ok");
                assert_eq!(evaluate(&mut client), 3);
                assert_eq!(edit(&mut client, NEXT, true)["result"]["status"], "Ok");
                assert_eq!(edit(&mut client, "let n = (", false)["result"]["status"], "CompileError");
                assert_eq!(evaluate(&mut client), 5);
                let source = client.call("Debugger.getScriptSource", json!({"scriptId":id}));
                assert_eq!(source["result"]["scriptSource"], REVISED);
                js.enter(|_| super::stop());
                drop(client);
                drop(closing);
            });
        });
    }
}
