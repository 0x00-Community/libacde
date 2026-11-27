use std::cell::RefCell;
use std::sync::Arc;

use serde_json::Value as Json;

use crate::host::Display;
use crate::host::bind;
use crate::host::binding::{Error, ErrorKind, Later, Value};

const NAME: &str = "acde.display";
const NOT_HERE: &str = "acde.display: this runtime has no compositor to configure (only acdebin-system's session has)";
const NIGHT_LIGHT: &str = "acde.display.setNightLight: there is no night light yet";
const BRIGHTNESS: std::ops::RangeInclusive<f64> = 0.0..=1.0;

#[cfg(target_os = "linux")]
pub(crate) type Backlight = crate::runtime::Power;

#[cfg(not(target_os = "linux"))]
#[derive(Clone)]
pub(crate) struct Backlight;

#[cfg(target_os = "linux")]
fn brightness() -> Option<f64> {
    crate::runtime::backlight_brightness()
}

#[cfg(not(target_os = "linux"))]
fn brightness() -> Option<f64> {
    None
}

#[cfg(target_os = "linux")]
fn set_brightness_on(backlight: &Backlight, value: f64) -> Result<Json, String> {
    backlight.call(crate::runtime::PowerCall::SetBrightness { value })
}

#[cfg(not(target_os = "linux"))]
fn set_brightness_on(_: &Backlight, _: f64) -> Result<Json, String> {
    Err(format!("{NAME}: no built-in backlight to set on this system"))
}

#[derive(Default)]
struct State {
    display: Option<Arc<dyn Display>>,
    power: Option<Backlight>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>, display: Option<Arc<dyn Display>>, power: Backlight) {
    adopt(display, power);
    let object = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, object, DISPLAY);
    bind::set(scope, natives, "display", object.into());
}

pub(crate) fn adopt(display: Option<Arc<dyn Display>>, power: Backlight) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.display = display;
        s.power = Some(power);
    });
}

pub fn clear() {
    let state = STATE.with(|s| std::mem::take(&mut *s.borrow_mut()));
    drop(state);
}

fn display() -> Result<Arc<dyn Display>, Error> {
    STATE.with(|s| s.borrow().display.clone()).ok_or_else(|| Error::new(ErrorKind::Error, NOT_HERE))
}

fn with_backlight(mut state: Json) -> Json {
    if let Some(displays) = state["displays"].as_array_mut() {
        for each in displays.iter_mut().filter(|d| d["builtin"].as_bool() == Some(true)) {
            each["brightness"] = brightness().map_or(Json::Null, Json::from);
        }
    }
    state
}

fn call(work: impl FnOnce(Arc<dyn Display>) -> Result<Json, String> + Send + 'static) -> Result<Value, Error> {
    let display = display()?;
    Ok(Value::Later(Later::new("acde-display-call", move || work(display).map(Value::json_or_undefined).map_err(Error::reply))))
}

crate::host::binding::natives! { pub(crate) DISPLAY:
    "state" => fn state(args) { call(|display| display.state().map(with_backlight)) }
    "configure" => fn configure(args) {
        let id = args.string(0);
        let patch = args.json(1).unwrap_or_default();
        if !patch.is_object() {
            return Err(Error::new(ErrorKind::Type, format!("{NAME}.configure: the patch is an object")));
        }
        call(move |display| display.configure(&id, &patch).map(|()| Json::Null))
    }
    "setBrightness" => fn set_brightness(args) {
        let id = args.string(0);
        let value = args.f64(1);
        if !BRIGHTNESS.contains(&value) {
            return Err(Error::new(ErrorKind::Range, format!("{NAME}.setBrightness: {value} is not in 0..1")));
        }
        let Some(power) = STATE.with(|s| s.borrow().power.clone()) else { return Err(Error::new(ErrorKind::Error, NOT_HERE)) };
        call(move |display| {
            let state = with_backlight(display.state()?);
            let found = state["displays"].as_array().and_then(|list| list.iter().find(|d| d["id"].as_str() == Some(id.as_str())).cloned());
            let found = found.ok_or_else(|| format!("{NAME}: no display {id}"))?;
            if found["brightness"].is_null() {
                return Err(format!("{NAME}: the brightness of {id} cannot be set here (only a built-in backlight)"));
            }
            set_brightness_on(&power, value)
        })
    }
    "setNightLight" => fn set_night_light(args) { Err(Error::new(ErrorKind::Error, NIGHT_LIGHT)) }
    "watch" => fn watch(args) {
        let Some(callback) = args.callback(0) else {
            return Err(Error::new(ErrorKind::Type, format!("{NAME}.watch: the callback is not a function")));
        };
        let display = display()?;
        display.listen(Box::new(move |state: Json| callback.call(vec![Value::Json(with_backlight(state))])));
        Ok(Value::Undefined)
    }
}
