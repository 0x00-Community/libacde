use std::cell::RefCell;
use std::collections::HashSet;

use crate::runtime::{DevCall, Devices, Topic};

use crate::host::bind;
use crate::host::binding::{Args, Error, ErrorKind, Later, Value};

#[derive(Default)]
struct State {
    devices: Option<Devices>,
    watchers: HashSet<u64>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>, devices: Devices) {
    adopt(devices);
    let object = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, object, DEVICES);
    bind::set(scope, natives, "devices", object.into());
}

pub(crate) fn adopt(devices: Devices) {
    STATE.with(|s| s.borrow_mut().devices = Some(devices));
}

pub fn clear() {
    let state = STATE.with(|s| std::mem::take(&mut *s.borrow_mut()));
    if let Some(devices) = &state.devices {
        for id in &state.watchers {
            devices.unlisten(*id);
        }
    }
}

fn devices() -> Result<Devices, Error> {
    STATE.with(|s| s.borrow().devices.clone()).ok_or_else(|| Error::new(ErrorKind::Error, "acde.devices: not given to this web"))
}

fn given_string(args: &mut dyn Args, i: usize) -> String {
    args.text(i).unwrap_or_default()
}

fn send(name: &str, args: &mut dyn Args, parse: impl FnOnce(&mut dyn Args) -> Option<DevCall>) -> Result<Value, Error> {
    let devices = devices()?;
    let call = parse(args).ok_or_else(|| Error::new(ErrorKind::Type, format!("acde.devices.{name}: bad arguments")))?;
    Ok(Value::Later(Later::new("acde-devices", move || devices.call(call).map(Value::json_or_undefined).map_err(Error::reply))))
}

crate::host::binding::natives! { pub(crate) DEVICES:
    "state" => fn state(args) { send("state", args, |_| Some(DevCall::State)) }
    "mount" => fn mount(args) { send("mount", args, |a| Some(DevCall::Mount { id: given_string(a, 0) })) }
    "unmount" => fn unmount(args) { send("unmount", args, |a| Some(DevCall::Unmount { id: given_string(a, 0) })) }
    "eject" => fn eject(args) { send("eject", args, |a| Some(DevCall::Eject { id: given_string(a, 0) })) }
    "setAutomount" => fn set_automount(args) { send("setAutomount", args, |a| Some(DevCall::SetAutomount { patch: a.json(0).unwrap_or_default() })) }
    "setDeviceAutomount" => fn set_device_automount(args) {
        send("setDeviceAutomount", args, |a| Some(DevCall::SetDeviceAutomount { id: given_string(a, 0), patch: a.json(1).unwrap_or_default() }))
    }
    "forgetDevice" => fn forget_device(args) { send("forgetDevice", args, |a| Some(DevCall::ForgetDevice { id: given_string(a, 0) })) }
    "setDefaultPrinter" => fn set_default_printer(args) { send("setDefaultPrinter", args, |a| Some(DevCall::SetDefaultPrinter { id: given_string(a, 0) })) }
    "pausePrinter" => fn pause_printer(args) { send("pausePrinter", args, |a| Some(DevCall::PausePrinter { id: given_string(a, 0) })) }
    "resumePrinter" => fn resume_printer(args) { send("resumePrinter", args, |a| Some(DevCall::ResumePrinter { id: given_string(a, 0) })) }
    "jobs" => fn jobs(args) { send("jobs", args, |a| Some(DevCall::Jobs { printer: given_string(a, 0) })) }
    "cancelJob" => fn cancel_job(args) {
        send("cancelJob", args, |a| Some(DevCall::CancelJob { printer: given_string(a, 0), job: i32::try_from(a.count(1)?).ok()? }))
    }
    "watch" => fn watch(args) {
        let kind = args.string(0);
        let Some(topic) = Topic::parse(&kind) else {
            return Err(Error::new(ErrorKind::Type, format!("acde:devices has no {kind} event")));
        };
        let Some(callback) = args.callback(1) else {
            return Err(Error::new(ErrorKind::Type, "acde.devices.watch: the callback is not a function"));
        };
        let devices = devices()?;
        let sink = move |value: serde_json::Value| if value.is_null() { callback.alive() } else { callback.call(vec![Value::Json(value)]) };
        let id = devices.listen(topic, sink);
        STATE.with(|s| s.borrow_mut().watchers.insert(id));
        Ok(Value::Number(id as f64))
    }
    "unwatch" => fn unwatch(args) {
        let n = args.f64(0);
        let id = if n.is_finite() && n >= 0.0 { n as u64 } else { 0 };
        let devices = devices()?;
        devices.unlisten(id);
        STATE.with(|s| s.borrow_mut().watchers.remove(&id));
        Ok(Value::Undefined)
    }
}
