use std::cell::RefCell;
use std::ffi::c_void;

use objc2_core_foundation::{CFRunLoop, kCFRunLoopDefaultMode};
use objc2_io_kit::IOPSNotificationCreateRunLoopSource;
use serde_json::{Value, json};

use super::super::iokit;

pub struct Battery;

struct Watch<'a> {
    sink: &'a dyn Fn(Value) -> bool,
    last: RefCell<Value>,
}

impl Battery {
    pub fn open() -> Result<Self, String> {
        Ok(Battery)
    }

    pub fn status(&self) -> Value {
        status_of(iokit::battery())
    }

    pub fn watch(&self, sink: impl Fn(Value) -> bool) -> Result<(), String> {
        let watch = Watch { sink: &sink, last: RefCell::new(self.status()) };
        let context = (&raw const watch).cast_mut().cast::<c_void>();
        let source = unsafe { IOPSNotificationCreateRunLoopSource(Some(changed), context) }.ok_or("IOPSNotificationCreateRunLoopSource failed")?;
        let run_loop = CFRunLoop::current().ok_or("no run loop on this thread")?;
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopDefaultMode });
        CFRunLoop::run();
        Ok(())
    }
}

unsafe extern "C-unwind" fn changed(context: *mut c_void) {
    let watch = unsafe { &*context.cast::<Watch>() };
    let now = status_of(iokit::battery());
    if *watch.last.borrow() == now {
        return;
    }
    watch.last.replace(now.clone());
    if !(watch.sink)(now)
        && let Some(run_loop) = CFRunLoop::current()
    {
        run_loop.stop();
    }
}

fn status_of(battery: Option<iokit::Battery>) -> Value {
    let Some(battery) = battery else {
        return json!({ "charging": true, "level": 1.0, "chargingTime": 0, "dischargingTime": null });
    };
    let full = battery.external && !battery.charging && battery.percent >= 100.0;
    let charging_time = match () {
        _ if full => Some(0),
        _ if battery.charging => battery.to_full_minutes.filter(|m| *m > 0).map(|m| m * 60),
        _ => None,
    };
    let discharging_time = (!battery.external).then(|| battery.to_empty_minutes.filter(|m| *m > 0).map(|m| m * 60)).flatten();
    json!({
        "charging": battery.external,
        "level": (battery.percent / 100.0).clamp(0.0, 1.0),
        "chargingTime": charging_time,
        "dischargingTime": discharging_time,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn battery(percent: f64, charging: bool, external: bool) -> iokit::Battery {
        iokit::Battery { percent, charging, external, watts: None, to_full_minutes: Some(30), to_empty_minutes: Some(120) }
    }

    #[test]
    fn a_mac_without_a_battery_reads_as_plugged_in_and_full() {
        assert_eq!(status_of(None), json!({ "charging": true, "level": 1.0, "chargingTime": 0, "dischargingTime": null }));
    }

    #[test]
    fn the_battery_reads_like_the_battery_status_api() {
        assert_eq!(status_of(Some(battery(50.0, true, true))), json!({ "charging": true, "level": 0.5, "chargingTime": 1800, "dischargingTime": null }));
        assert_eq!(status_of(Some(battery(40.0, false, false))), json!({ "charging": false, "level": 0.4, "chargingTime": null, "dischargingTime": 7200 }));
        assert_eq!(status_of(Some(battery(100.0, false, true))), json!({ "charging": true, "level": 1.0, "chargingTime": 0, "dischargingTime": null }));
    }

    #[test]
    fn this_mac_has_a_reading() {
        let status = Battery::open().unwrap().status();
        assert!(status["level"].as_f64().is_some_and(|l| (0.0..=1.0).contains(&l)), "{status}");
    }
}
