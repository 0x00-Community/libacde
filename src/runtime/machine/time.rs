use std::fs;

use serde_json::{Value, json};
use zbus::blocking::Proxy;
use zbus::zvariant::OwnedObjectPath;

use super::system::{read, said, system_bus};

const TIMESYNCD: &str = "systemd-timesyncd.service";
const AUTOMATIC_TIME: &str = "org.freedesktop.timedate1.AutomaticTimeSyncEnabled";

type NtpMessage = (u32, u32, u32, u32, i32, u64, u64, Vec<u8>, u64, u64, u64, u64, bool, u64, u64);

fn proxy(service: &str, path: &str, interface: &str) -> Result<Proxy<'static>, String> {
    let bus = system_bus()?;
    Proxy::new(&bus, service.to_owned(), path.to_owned(), interface.to_owned()).map_err(said)
}

fn timedate() -> Result<Proxy<'static>, String> {
    proxy("org.freedesktop.timedate1", "/org/freedesktop/timedate1", "org.freedesktop.timedate1")
}

fn local_zone() -> String {
    fs::read_link("/etc/localtime")
        .ok()
        .and_then(|target| {
            let target = target.to_string_lossy().into_owned();
            target.split_once("zoneinfo/").map(|(_, zone)| zone.to_owned())
        })
        .or_else(|| read("/etc/timezone"))
        .unwrap_or_else(|| "UTC".to_owned())
}

struct Synced {
    last: Option<u64>,
    server: Option<String>,
}

impl Synced {
    fn read() -> Self {
        let Ok(manager) = proxy("org.freedesktop.timesync1", "/org/freedesktop/timesync1", "org.freedesktop.timesync1.Manager") else {
            return Synced { last: None, server: None };
        };
        let message = manager.get_property::<NtpMessage>("NTPMessage").ok();
        let last = message.filter(|m| m.11 > 0 && !m.12).map(|m| m.11 / 1000);
        let server = manager.get_property::<String>("ServerName").ok().filter(|name| !name.is_empty());
        Synced { last, server }
    }
}

pub(super) fn time() -> Value {
    let timedate = timedate().ok();
    let zone = timedate.as_ref().and_then(|p| p.get_property::<String>("Timezone").ok());
    let flag = |name: &str| timedate.as_ref().and_then(|p| p.get_property::<bool>(name).ok()).unwrap_or(false);
    let synced = Synced::read();
    json!({
        "canSetTime": zone.is_some(),
        "timezone": zone.filter(|z| !z.is_empty()).unwrap_or_else(local_zone),
        "ntp": flag("NTP"),
        "canNtp": flag("CanNTP"),
        "synchronized": flag("NTPSynchronized"),
        "lastSync": synced.last,
        "server": synced.server,
    })
}

pub(super) fn timezones() -> Result<Value, String> {
    let zones: Vec<String> = timedate()?.call("ListTimezones", &()).map_err(said)?;
    Ok(json!(zones))
}

pub(super) fn set_timezone(zone: &str) -> Result<Value, String> {
    if zone.is_empty() || zone.contains("..") {
        return Err(crate::runtime::bad_request(format!("not a time zone: {zone}")));
    }
    timedate()?.call::<_, _, ()>("SetTimezone", &(zone, false)).map(|()| Value::Null).map_err(said)
}

pub(super) fn set_ntp(on: bool) -> Result<Value, String> {
    timedate()?.call::<_, _, ()>("SetNTP", &(on, false)).map(|()| Value::Null).map_err(said)
}

pub(super) fn set_time(epoch_ms: f64) -> Result<Value, String> {
    if !epoch_ms.is_finite() || epoch_ms < 0.0 {
        return Err(crate::runtime::bad_request(format!("not a time: {epoch_ms}")));
    }
    let usec = (epoch_ms * 1000.0) as i64;
    match timedate()?.call::<_, _, ()>("SetTime", &(usec, false, false)) {
        Ok(()) => Ok(Value::Null),
        Err(zbus::Error::MethodError(name, _, _)) if name.as_str() == AUTOMATIC_TIME => {
            Err(crate::runtime::bad_request("turn off automatic time before setting the time by hand"))
        }
        Err(error) => Err(said(error)),
    }
}

pub(super) fn sync_now() -> Result<Value, String> {
    if !timedate()?.get_property::<bool>("NTP").map_err(said)? {
        return Err(crate::runtime::bad_request("automatic time is off"));
    }
    let systemd = proxy("org.freedesktop.systemd1", "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager")?;
    systemd.call::<_, _, OwnedObjectPath>("RestartUnit", &(TIMESYNCD, "replace")).map(|_| Value::Null).map_err(said)
}
