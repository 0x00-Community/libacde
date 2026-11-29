use std::fs;

use serde_json::{Value, json};
use zbus::blocking::Proxy;

use super::system::{read, said, system_bus};

fn timedate() -> Result<Proxy<'static>, String> {
    let bus = system_bus()?;
    Proxy::new(&bus, "org.freedesktop.timedate1", "/org/freedesktop/timedate1", "org.freedesktop.timedate1").map_err(said)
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

pub(super) fn time() -> Value {
    match timedate() {
        Ok(proxy) => {
            let zone = proxy.get_property::<String>("Timezone").ok().filter(|z| !z.is_empty()).unwrap_or_else(local_zone);
            let ntp = proxy.get_property::<bool>("NTP").unwrap_or(false);
            let can_ntp = proxy.get_property::<bool>("CanNTP").unwrap_or(false);
            json!({ "timezone": zone, "ntp": ntp, "canSetTime": can_ntp })
        }
        Err(_) => json!({ "timezone": local_zone(), "ntp": false, "canSetTime": false }),
    }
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
