use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use serde_json::{Value as Json, json};

use crate::terminal::{OpenOptions, Refusal, Submitted, TerminalEvent, TerminalHost};

use crate::host::bind;
use crate::host::binding::{Args, Error, ErrorKind, Executor, Later, Value};
use crate::host::offload::Queue;

const NAME: &str = "acde.terminal";
const NOT_GIVEN: &str = "acde.terminal: not given to this web";

#[derive(Default)]
struct State {
    terminals: Option<Arc<dyn TerminalHost>>,
    queue: Option<Arc<dyn Executor>>,
    opened: Opened,
}

#[derive(Default)]
struct Owned {
    ids: HashSet<String>,
    ended: bool,
}

type Opened = Arc<Mutex<Owned>>;

impl Drop for State {
    fn drop(&mut self) {
        let Some(terminals) = self.terminals.take() else { return };
        let ids = {
            let mut owned = owned(&self.opened);
            owned.ended = true;
            std::mem::take(&mut owned.ids)
        };
        for id in ids {
            terminals.close(&id);
        }
    }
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

fn queue(s: &mut State) -> Result<Arc<dyn Executor>, Error> {
    if let Some(queue) = &s.queue {
        return Ok(queue.clone());
    }
    let queue: Arc<dyn Executor> = Arc::new(Queue::new("acde-terminal").map_err(|e| Error::new(ErrorKind::Error, format!("{NAME}: {e}")))?);
    s.queue = Some(queue.clone());
    Ok(queue)
}

fn with_terminals(work: impl FnOnce(&dyn TerminalHost, &Opened) -> Result<Json, Refusal> + Send + 'static) -> Result<Value, Error> {
    let (terminals, queue, opened) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let terminals = s.terminals.clone().ok_or_else(|| Error::new(ErrorKind::Error, NOT_GIVEN))?;
        Ok::<_, Error>((terminals, queue(&mut s)?, s.opened.clone()))
    })?;
    Ok(Value::Later(Later::on(queue, move || work(terminals.as_ref(), &opened).map(Value::Json).map_err(|refused| Error::reply(String::from(refused))))))
}

fn open_owned(t: &dyn TerminalHost, opened: &Opened, options: OpenOptions) -> Result<String, Refusal> {
    let id = t.open(options)?;
    let mut owned = owned(opened);
    if owned.ended {
        drop(owned);
        t.close(&id);
        return Err(Refusal::new(410, "gone", "the page that opened the terminal is gone"));
    }
    owned.ids.insert(id.clone());
    Ok(id)
}

fn owned(opened: &Opened) -> std::sync::MutexGuard<'_, Owned> {
    opened.lock().unwrap_or_else(|e| e.into_inner())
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
        with_terminals(move |t, opened| Ok(json!({"id": open_owned(t, opened, options?)?})))
    }
    "subscribe" => fn subscribe(args) {
        let id = args.string(0);
        let Some(callback) = args.callback(1) else {
            return Err(Error::new(ErrorKind::Type, format!("{NAME}.subscribe: the callback is not a function")));
        };
        let sink = Box::new(move |events: Vec<TerminalEvent>| callback.call(vec![Value::Json(json!(events))]));
        with_terminals(move |t, _| t.listen(&id, sink).map(|()| Json::Null))
    }
    "input" => fn input(args) {
        let (id, data) = (args.string(0), args.string(1));
        with_terminals(move |t, _| t.input(&id, data).map(|()| json!({"ok": true})))
    }
    "submit" => fn submit(args) {
        let (id, text) = (args.string(0), args.string(1));
        let token = args.json(2).and_then(|options| options["token"].as_str().map(str::to_owned));
        let Some(token) = token else {
            return Err(Error::new(ErrorKind::Type, format!("{NAME}.submit: options.token is the token of the Agent's input")));
        };
        let terminals = STATE.with(|s| s.borrow().terminals.clone()).ok_or_else(|| Error::new(ErrorKind::Error, NOT_GIVEN))?;
        let (later, settle) = Later::deferred();
        terminals.submit(&id, text, token, Box::new(move |result| match result {
            Ok(Submitted::Written) => settle.ok(Value::Json(json!({"ok": true}))),
            Ok(Submitted::Done(reason)) => settle.ok(Value::Json(json!({"ok": true, "done": true, "reason": reason}))),
            Err(refused) => settle.fail(Error::reply(String::from(refused))),
        }));
        Ok(Value::Later(later))
    }
    "resize" => fn resize(args) {
        let id = args.string(0);
        let (cols, rows) = (args.f64(1), args.f64(2));
        with_terminals(move |t, _| t.resize(&id, cols, rows).map(|(cols, rows)| json!({"cols": cols, "rows": rows})))
    }
    "close" => fn close(args) {
        let id = args.string(0);
        with_terminals(move |t, opened| {
            t.close(&id);
            owned(opened).ids.remove(&id);
            Ok(json!({"closed": id}))
        })
    }
    "shells" => fn shells(args) { with_terminals(|t, _| Ok(json!(t.shells()))) }
    "limits" => fn limits(args) { with_terminals(|t, _| Ok(json!(t.limits()))) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::{Limits, Shell, Sink};

    #[derive(Default)]
    struct Fake {
        next: Mutex<u32>,
        closed: Mutex<Vec<String>>,
    }

    impl TerminalHost for Fake {
        fn open(&self, _: OpenOptions) -> Result<String, Refusal> {
            let mut next = self.next.lock().unwrap();
            *next += 1;
            Ok(format!("t{next}"))
        }
        fn input(&self, _: &str, _: String) -> Result<(), Refusal> {
            Ok(())
        }
        fn resize(&self, _: &str, cols: f64, rows: f64) -> Result<(u32, u32), Refusal> {
            Ok((cols as u32, rows as u32))
        }
        fn close(&self, id: &str) {
            self.closed.lock().unwrap().push(id.to_owned());
        }
        fn listen(&self, _: &str, _: Sink) -> Result<(), Refusal> {
            Ok(())
        }
        fn shells(&self) -> Vec<Shell> {
            Vec::new()
        }
        fn limits(&self) -> Limits {
            Limits { max: 8, open: 0 }
        }
        fn close_all(&self) {}
    }

    fn size() -> OpenOptions {
        OpenOptions { cols: 80.0, rows: 24.0, command: None, cwd: None, env: None }
    }

    #[test]
    fn a_web_that_ends_closes_the_terminals_it_left_open() {
        let fake = Arc::new(Fake::default());
        let host: Arc<dyn TerminalHost> = fake.clone();
        std::thread::spawn(move || {
            adopt(host.clone());
            let opened = STATE.with(|s| s.borrow().opened.clone());
            let first = open_owned(host.as_ref(), &opened, size()).unwrap();
            let second = open_owned(host.as_ref(), &opened, size()).unwrap();
            host.close(&first);
            owned(&opened).ids.remove(&first);
            assert_eq!(second, "t2");
        })
        .join()
        .unwrap();
        assert_eq!(*fake.closed.lock().unwrap(), ["t1", "t2"], "t1 by the page, t2 when its thread ended");
    }

    #[test]
    fn an_open_that_returns_after_the_web_ended_is_closed_at_once() {
        let fake = Fake::default();
        let opened: Opened = Arc::new(Mutex::new(Owned { ids: HashSet::new(), ended: true }));
        let refused = open_owned(&fake, &opened, size()).unwrap_err();
        assert_eq!(refused.status, 410);
        assert_eq!(*fake.closed.lock().unwrap(), ["t1"]);
        assert!(owned(&opened).ids.is_empty());
    }

    #[test]
    fn a_host_without_a_session_manager_refuses_an_agents_line() {
        let answer = Arc::new(Mutex::new(None));
        let given = answer.clone();
        Fake::default().submit("t1", "ls".into(), "tok".into(), Box::new(move |result| *given.lock().unwrap() = Some(result)));
        let refused = answer.lock().unwrap().take().unwrap().unwrap_err();
        assert_eq!((refused.status, refused.code.as_str()), (501, "unsupported"));
    }
}
