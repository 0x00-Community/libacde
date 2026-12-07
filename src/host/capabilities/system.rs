use std::cell::Cell;

use crate::runtime::{SysCall, system_call};

use crate::host::binding::{Error, ErrorKind, Later, Value, Values};

thread_local! {
    static CHANGES: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Change,
}

pub(crate) fn adopt(access: Access) -> Values {
    let changes = access == Access::Change;
    CHANGES.set(changes);
    vec![("changes", changes.into())]
}

fn send(call: SysCall) -> Result<Value, Error> {
    Ok(Value::Later(Later::new("acde-system", move || system_call(call).map(Value::json_or_undefined).map_err(Error::reply))))
}

fn change(call: SysCall) -> Result<Value, Error> {
    if !CHANGES.get() {
        return Err(Error::new(ErrorKind::Error, "acde:system: changing the system is not given to this app (system apps and the desktop only)"));
    }
    send(call)
}

crate::host::binding::natives! { pub(crate) SYSTEM:
    "info" => fn info(args) { send(SysCall::Info { serial: CHANGES.get() }) }
    "storage" => fn storage(args) { send(SysCall::Storage) }
    "time" => fn time(args) { send(SysCall::Time) }
    "timezones" => fn timezones(args) { send(SysCall::Timezones) }
    "setTimezone" => fn set_timezone(args) { change(SysCall::SetTimezone { zone: args.string(0) }) }
    "setNtp" => fn set_ntp(args) { change(SysCall::SetNtp { on: args.bool(0) }) }
    "setTime" => fn set_time(args) { change(SysCall::SetTime { epoch_ms: args.f64(0) }) }
    "syncNow" => fn sync_now(args) { change(SysCall::SyncNow) }
    "setHostname" => fn set_hostname(args) { change(SysCall::SetHostname { name: args.string(0) }) }
    "user" => fn user(args) { send(SysCall::User) }
}
