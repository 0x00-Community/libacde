use std::cell::RefCell;
use std::sync::Arc;

use serde_json::Value as Json;

use crate::host::Input;
use crate::host::bind;
use crate::host::binding::{Error, ErrorKind, Later, Value};

const NAME: &str = "acde.input";
const NOT_HERE: &str = "acde.input: this runtime has no compositor to configure (only acdebin-system's session has)";

#[derive(Default)]
struct State {
    input: Option<Arc<dyn Input>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>, input: Option<Arc<dyn Input>>) {
    adopt(input);
    let object = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, object, INPUT);
    bind::set(scope, natives, "input", object.into());
}

pub(crate) fn adopt(input: Option<Arc<dyn Input>>) {
    STATE.with(|s| s.borrow_mut().input = input);
}

pub fn clear() {
    let state = STATE.with(|s| std::mem::take(&mut *s.borrow_mut()));
    drop(state);
}

fn input() -> Result<Arc<dyn Input>, Error> {
    STATE.with(|s| s.borrow().input.clone()).ok_or_else(|| Error::new(ErrorKind::Error, NOT_HERE))
}

fn call(work: impl FnOnce(Arc<dyn Input>) -> Result<Json, String> + Send + 'static) -> Result<Value, Error> {
    let input = input()?;
    Ok(Value::Later(Later::new("acde-input-call", move || work(input).map(Value::json_or_undefined).map_err(Error::reply))))
}

fn with_ime(mut state: Json) -> Json {
    cfg_select! {
        target_os = "linux" => {
            if let Some(fields) = state.as_object_mut() {
                fields.insert("ime".into(), crate::runtime::ime_state(&crate::runtime::Fcitx));
            }
        }
        _ => {}
    }
    state
}

fn split(mut patch: Json) -> (Json, Option<Json>) {
    let ime = patch.as_object_mut().and_then(|fields| fields.remove("ime"));
    (patch, ime)
}

fn set_ime(patch: Option<Json>) -> Result<(), String> {
    let Some(patch) = patch else { return Ok(()) };
    cfg_select! {
        target_os = "linux" => crate::runtime::ime_apply(&crate::runtime::Fcitx, &patch),
        _ => {
            let _ = patch;
            Err(format!("{NAME}.set: no input method framework here"))
        }
    }
}

fn read_catalog() -> Result<Json, String> {
    cfg_select! {
        target_os = "linux" => {
            let mut catalog = crate::runtime::XkbCatalog::read()?;
            if let Some(fields) = catalog.as_object_mut() {
                fields.insert("imes".into(), crate::runtime::ime_catalog(&crate::runtime::Fcitx));
            }
            Ok(catalog)
        }
        _ => Err(format!("{NAME}.catalog: no xkeyboard-config here")),
    }
}

crate::host::binding::natives! { pub(crate) INPUT:
    "state" => fn state(args) { call(|input| input.state().map(with_ime)) }
    "set" => fn set(args) {
        let patch = args.json(0).unwrap_or_default();
        if !patch.is_object() {
            return Err(Error::new(ErrorKind::Type, format!("{NAME}.set: the patch is an object")));
        }
        let (patch, ime) = split(patch);
        call(move |input| {
            let rest = patch.as_object().is_some_and(|fields| !fields.is_empty());
            if rest {
                input.set(&patch)?;
            }
            set_ime(ime).map(|()| Json::Null)
        })
    }
    "catalog" => fn catalog(args) {
        Ok(Value::Later(Later::new("acde-input-catalog", || read_catalog().map(Value::json_or_undefined).map_err(Error::reply))))
    }
    "watch" => fn watch(args) {
        let Some(callback) = args.callback(0) else {
            return Err(Error::new(ErrorKind::Type, format!("{NAME}.watch: the callback is not a function")));
        };
        let input = input()?;
        let sent = callback.clone();
        input.listen(Box::new(move |state: Json| sent.call(vec![Value::Json(with_ime(state))])));
        cfg_select! {
            target_os = "linux" => {
                let source = input.clone();
                crate::runtime::Fcitx::watch(move || match source.state() {
                    Ok(state) => callback.call(vec![Value::Json(with_ime(state))]),
                    Err(_) => true,
                });
            }
            _ => drop(callback),
        }
        Ok(Value::Undefined)
    }
}
