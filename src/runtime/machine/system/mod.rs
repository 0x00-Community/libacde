#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
mod timedated;

#[cfg(target_os = "linux")]
use linux as os;
#[cfg(target_os = "macos")]
use macos as os;

use serde_json::Value;

pub enum SysCall {
    Info { serial: bool },
    Storage,
    Time,
    Timezones,
    SetTimezone { zone: String },
    SetNtp { on: bool },
    SetTime { epoch_ms: f64 },
    SyncNow,
    SetHostname { name: String },
    User,
}

pub fn system_call(call: SysCall) -> Result<Value, String> {
    match call {
        SysCall::Info { serial } => {
            let mut info = os::info();
            if !serial {
                info["serial"] = Value::Null;
            }
            Ok(info)
        }
        SysCall::Storage => Ok(os::storage()),
        SysCall::Time => Ok(os::time()),
        SysCall::Timezones => os::timezones(),
        SysCall::SetTimezone { zone } => os::set_timezone(&zone),
        SysCall::SetNtp { on } => os::set_ntp(on),
        SysCall::SetTime { epoch_ms } => os::set_time(epoch_ms),
        SysCall::SyncNow => os::sync_now(),
        SysCall::SetHostname { name } => os::set_hostname(&name),
        SysCall::User => Ok(os::user()),
    }
}

const SKIP_GIB: u64 = 1 << 30;

fn linked_zone() -> Option<String> {
    let target = std::fs::read_link("/etc/localtime").ok()?;
    zone_of(&target.to_string_lossy())
}

fn zone_of(target: &str) -> Option<String> {
    target.split_once("zoneinfo/").map(|(_, zone)| zone.to_owned())
}
