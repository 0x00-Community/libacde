use std::cell::RefCell;

use crate::runtime::{Power, PowerCall};

use crate::host::bind;
use crate::host::binding::{Args, Error, ErrorKind, Later, Value};

#[derive(Default)]
struct State {
    power: Option<Power>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>, power: Power) {
    adopt(power);
    let object = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, object, POWER);
    bind::set(scope, natives, "power", object.into());
}

pub(crate) fn adopt(power: Power) {
    STATE.with(|s| s.borrow_mut().power = Some(power));
}

pub fn clear() {
    let state = STATE.with(|s| std::mem::take(&mut *s.borrow_mut()));
    drop(state);
}

fn power() -> Result<Power, Error> {
    STATE.with(|s| s.borrow().power.clone()).ok_or_else(|| Error::new(ErrorKind::Error, "acde.power: not given to this web"))
}

fn send(call: PowerCall) -> Result<Value, Error> {
    let power = power()?;
    Ok(Value::Later(Later::new("acde-power-call", move || power.call(call).map(Value::json_or_undefined).map_err(Error::reply))))
}

fn seconds(args: &mut dyn Args, i: usize) -> Option<u32> {
    Some(args.f64(i)).filter(|n| n.is_finite() && *n > 0.0).map(|n| n.round().min(f64::from(u32::MAX)) as u32)
}

crate::host::binding::natives! { pub(crate) POWER:
    "state" => fn state(args) { send(PowerCall::State) }
    "setProfile" => fn set_profile(args) { send(PowerCall::SetProfile { profile: args.string(0) }) }
    "configure" => fn configure(args) { send(PowerCall::Configure { patch: args.json(0).unwrap_or_default() }) }
    "setScreenOff" => fn set_screen_off(args) { send(PowerCall::SetScreenOff { seconds: seconds(args, 0) }) }
    "setSleep" => fn set_sleep(args) { send(PowerCall::SetSleep { seconds: seconds(args, 0) }) }
    "suspend" => fn suspend(args) { send(PowerCall::Suspend) }
    "hibernate" => fn hibernate(args) { send(PowerCall::Hibernate) }
    "setBrightness" => fn set_brightness(args) { send(PowerCall::SetBrightness { value: args.f64(0) }) }
    "setChargeLimit" => fn set_charge_limit(args) { send(PowerCall::SetChargeLimit { end: seconds(args, 0) }) }
    "watch" => fn watch(args) {
        let Some(callback) = args.callback(0) else {
            return Err(Error::new(ErrorKind::Type, "acde.power.watch: the callback is not a function"));
        };
        let power = power()?;
        let listened = power.listen(move |event: serde_json::Value| callback.call(vec![Value::Json(event)]));
        listened.map_err(|e| Error::new(ErrorKind::Error, format!("acde.power.watch: {e}")))?;
        Ok(Value::Undefined)
    }
}
