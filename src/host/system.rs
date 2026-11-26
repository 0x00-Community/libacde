use crate::runtime::{SysCall, system_call};

use crate::host::binding::{Error, Later, Value};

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
    "setHostname" => fn set_hostname(args) { send(SysCall::SetHostname { name: args.string(0) }) }
    "user" => fn user(args) { send(SysCall::User) }
}
