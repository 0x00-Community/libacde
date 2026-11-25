use std::cell::RefCell;

use crate::runtime::{ProcCall, Processes};

use crate::host::bind;
use crate::host::binding::{Args, Error, ErrorKind, Later, Value};

thread_local! {
    static STATE: RefCell<Option<Processes>> = const { RefCell::new(None) };
}

pub fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>, processes: Processes) {
    let can_signal = processes.can_signal();
    STATE.with(|p| *p.borrow_mut() = Some(processes));
    let object = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, object, PROCESSES);
    let can_signal = v8::Boolean::new(scope, can_signal).into();
    bind::set(scope, object, "canSignal", can_signal);
    bind::set(scope, natives, "processes", object.into());
}

pub fn clear() {
    STATE.with(|p| p.borrow_mut().take());
}

fn send(call: ProcCall) -> Result<Value, Error> {
    let processes = STATE.with(|p| p.borrow().clone()).ok_or_else(|| Error::new(ErrorKind::Error, "acde:processes: not given to this web"))?;
    Ok(Value::Later(Later::new("acde-processes", move || processes.call(call).map(Value::json_or_undefined).map_err(Error::reply))))
}

fn pid(args: &mut dyn Args, method: &str) -> Result<i64, Error> {
    let pid = args.f64(0);
    if pid.is_finite() && pid.fract() == 0.0 {
        return Ok(pid as i64);
    }
    Err(Error::new(ErrorKind::Type, format!("acde:processes {method}: the process id is not an integer")))
}

crate::host::binding::natives! { pub(crate) PROCESSES:
    "sample" => fn sample(args) { send(ProcCall::Sample) }
    "details" => fn details(args) { send(ProcCall::Details { pid: pid(args, "details")? }) }
    "signal" => fn signal(args) { send(ProcCall::Signal { pid: pid(args, "signal")?, signal: args.string(1) }) }
}
