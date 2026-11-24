use std::cell::RefCell;
use std::sync::Arc;

use serde_json::{Value as Json, json};

use crate::terminal::{OpenOptions, Refusal, TerminalEvent, TerminalHost};

use crate::host::bind;
use crate::host::binding::{Args, Error, ErrorKind, Executor, Later, Value};
use crate::host::offload::Queue;

const NAME: &str = "acde.terminal";
const NOT_GIVEN: &str = "acde.terminal: not given to this web";

#[derive(Default)]
struct State {
    terminals: Option<Arc<dyn TerminalHost>>,
    queue: Option<Arc<dyn Executor>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>, terminals: Arc<dyn TerminalHost>) {
    adopt(terminals);
    let terminal = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, terminal, TERMINAL);
    bind::set(scope, natives, "terminal", terminal.into());
}

pub(crate) fn adopt(terminals: Arc<dyn TerminalHost>) {
    STATE.with(|s| s.borrow_mut().terminals = Some(terminals));
}

#[cfg(feature = "engine-j8")]
pub fn clear() {
    let state = STATE.with(|s| std::mem::take(&mut *s.borrow_mut()));
    drop(state);
}

fn queue(s: &mut State) -> Result<Arc<dyn Executor>, Error> {
    if let Some(queue) = &s.queue {
        return Ok(queue.clone());
    }
    let queue: Arc<dyn Executor> = Arc::new(Queue::new("acde-terminal").map_err(|e| Error::new(ErrorKind::Error, format!("{NAME}: {e}")))?);
    s.queue = Some(queue.clone());
    Ok(queue)
}

fn with_terminals(work: impl FnOnce(&dyn TerminalHost) -> Result<Json, Refusal> + Send + 'static) -> Result<Value, Error> {
    let (terminals, queue) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let terminals = s.terminals.clone().ok_or_else(|| Error::new(ErrorKind::Error, NOT_GIVEN))?;
        Ok::<_, Error>((terminals, queue(&mut s)?))
    })?;
    Ok(Value::Later(Later::on(queue, move || work(terminals.as_ref()).map(Value::Json).map_err(|refused| Error::reply(String::from(refused))))))
}

fn given_options(args: &mut dyn Args, i: usize) -> Result<Option<Json>, Refusal> {
    if !args.given(i) {
        return Ok(None);
    }
    match args.json(i) {
        Some(options @ (Json::Object(_) | Json::Array(_))) => Ok(Some(options)),
        _ => Err(Refusal::new(400, "invalid_request", "options must be an object of JSON values")),
    }
}

crate::host::binding::natives! { pub(crate) TERMINAL:
    "open" => fn open(args) {
        let (cols, rows) = (args.f64(0), args.f64(1));
        let options = given_options(args, 2).and_then(|given| OpenOptions::parse(cols, rows, given));
        with_terminals(move |t| Ok(json!({"id": t.open(options?)?})))
    }
    "subscribe" => fn subscribe(args) {
        let id = args.string(0);
        let Some(callback) = args.callback(1) else {
            return Err(Error::new(ErrorKind::Type, format!("{NAME}.subscribe: the callback is not a function")));
        };
        let sink = Box::new(move |events: Vec<TerminalEvent>| callback.call(vec![Value::Json(json!(events))]));
        with_terminals(move |t| t.listen(&id, sink).map(|()| Json::Null))
    }
    "input" => fn input(args) {
        let (id, data) = (args.string(0), args.string(1));
        with_terminals(move |t| t.input(&id, data).map(|()| json!({"ok": true})))
    }
    "resize" => fn resize(args) {
        let id = args.string(0);
        let (cols, rows) = (args.f64(1), args.f64(2));
        with_terminals(move |t| t.resize(&id, cols, rows).map(|(cols, rows)| json!({"cols": cols, "rows": rows})))
    }
    "close" => fn close(args) {
        let id = args.string(0);
        with_terminals(move |t| {
            t.close(&id);
            Ok(json!({"closed": id}))
        })
    }
    "shells" => fn shells(args) { with_terminals(|t| Ok(json!(t.shells()))) }
    "limits" => fn limits(args) { with_terminals(|t| Ok(json!(t.limits()))) }
}
