use crate::runtime::{SysCall, system_call};

use crate::host::bind;
use crate::host::binding::{Error, Later, Value};

pub fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>) {
    let system = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, system, SYSTEM);
    bind::set(scope, natives, "system", system.into());
}

fn send(call: SysCall) -> Result<Value, Error> {
    Ok(Value::Later(Later::new("acde-system", move || system_call(call).map(Value::json_or_undefined).map_err(Error::reply))))
}

crate::host::binding::natives! { pub(crate) SYSTEM:
    "info" => fn info(args) { send(SysCall::Info) }
    "storage" => fn storage(args) { send(SysCall::Storage) }
    "time" => fn time(args) { send(SysCall::Time) }
    "timezones" => fn timezones(args) { send(SysCall::Timezones) }
    "setTimezone" => fn set_timezone(args) { send(SysCall::SetTimezone { zone: args.string(0) }) }
    "setNtp" => fn set_ntp(args) { send(SysCall::SetNtp { on: args.bool(0) }) }
    "setTime" => fn set_time(args) { send(SysCall::SetTime { epoch_ms: args.f64(0) }) }
    "syncNow" => fn sync_now(args) { send(SysCall::SyncNow) }
    "setHostname" => fn set_hostname(args) { send(SysCall::SetHostname { name: args.string(0) }) }
    "user" => fn user(args) { send(SysCall::User) }
}
