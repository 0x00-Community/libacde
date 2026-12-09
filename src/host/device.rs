use std::cell::RefCell;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::host::binding::Post;
#[cfg(target_os = "linux")]
use crate::host::binding::Runner;
#[cfg(target_os = "linux")]
use crate::host::binding::Slab;
use crate::host::binding::{Callback, Error, ErrorKind, Later, Value};

#[derive(Default)]
struct State {
    idle_granted: bool,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    battery: Option<Callback>,
    #[cfg(target_os = "linux")]
    idle: Option<Callback>,
    #[cfg(target_os = "linux")]
    locks: Slab<crate::runtime::WakeLock>,
}

crate::host::realm::realm_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn clear() {
    STATE.with(|s| std::mem::take(&mut *s.borrow_mut()));
}

pub(crate) fn adopt(idle_granted: bool) {
    STATE.with(|s| s.borrow_mut().idle_granted = idle_granted);
}

#[cfg_attr(all(not(target_os = "linux"), not(test)), expect(dead_code, reason = "the idle natives are Linux-only"))]
fn idle_granted(what: &str) -> Result<(), Error> {
    match STATE.with(|s| s.borrow().idle_granted) {
        true => Ok(()),
        false => Err(Error::failure(format!("{what}: this app is not granted idleDetection"), None, "NotAllowedError")),
    }
}

fn status() -> serde_json::Value {
    cfg_select! {
        any(target_os = "linux", target_os = "macos") => crate::runtime::Battery::open().map_or_else(|_| plugged(), |b| b.status()),
        _ => plugged(),
    }
}

fn plugged() -> serde_json::Value {
    serde_json::json!({ "charging": true, "level": 1.0, "chargingTime": 0, "dischargingTime": null })
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn deliver(pick: fn(&State) -> Option<&Callback>, status: serde_json::Value) {
    let Some(callback) = STATE.with(|s| pick(&s.borrow()).cloned()) else { return };
    callback.call(vec![Value::Json(status)]);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn watching(
    thread: &'static str,
    post: Post,
    pick: fn(&State) -> Option<&Callback>,
    watch: impl FnOnce(&dyn Fn(serde_json::Value) -> bool) -> Result<(), String> + Send + 'static,
) {
    let started = std::thread::Builder::new().name(thread.into()).spawn(move || {
        let sink = |status: serde_json::Value| post.post(move || deliver(pick, status));
        if let Err(e) = watch(&sink) {
            log::debug!("{thread}: {e}");
        }
    });
    if let Err(e) = started {
        log::warn!("{thread}: {e}");
    }
}

fn callback_arg(args: &mut dyn crate::host::binding::Args, what: &str) -> Result<Callback, Error> {
    args.callback(0).ok_or_else(|| Error::new(ErrorKind::Type, format!("{what}: the callback is not a function")))
}

crate::host::binding::natives! { pub(crate) DEVICE:
    "battery" => fn battery(args) {
        Ok(Value::Later(Later::new("acde-battery", || Ok(Value::Json(status())))))
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    "watchBattery" => fn watch_battery(args) {
        let callback = callback_arg(args, "watchBattery")?;
        if STATE.with(|s| s.borrow_mut().battery.replace(callback).is_none()) {
            watching("acde-battery", args.post(), |s| s.battery.as_ref(), |sink| crate::runtime::Battery::open().and_then(|b| b.watch(sink)));
        }
        Ok(Value::Undefined)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    "watchBattery" => fn watch_battery(args) {
        callback_arg(args, "watchBattery")?;
        Ok(Value::Undefined)
    }
    #[cfg(target_os = "linux")]
    "wakeLock" => fn wake_lock(args) {
        let why = args.string(0);
        let acquired = |lock: crate::runtime::WakeLock| Ok(Value::from(STATE.with(|s| s.borrow_mut().locks.add(lock))));
        let acquire = move || crate::runtime::WakeLock::acquire(&why).map_err(|message| Error::failure(message, None, "NotAllowedError"));
        Ok(Value::Later(Later::then(Runner::Thread("acde-wake-lock"), acquire, acquired)))
    }
    #[cfg(target_os = "linux")]
    "releaseWakeLock" => fn release_wake_lock(args) {
        let id = args.u32(0);
        STATE.with(|s| s.borrow_mut().locks.remove(&id));
        Ok(Value::Undefined)
    }
    #[cfg(target_os = "linux")]
    "idle" => fn idle(args) {
        idle_granted("idle")?;
        let status = || crate::runtime::Idle::open()?.status();
        Ok(Value::Later(Later::new("acde-idle", move || status().map(Value::Json).map_err(Error::reply))))
    }
    #[cfg(target_os = "linux")]
    "watchIdle" => fn watch_idle(args) {
        let callback = callback_arg(args, "watchIdle")?;
        idle_granted("watchIdle")?;
        if STATE.with(|s| s.borrow_mut().idle.replace(callback).is_none()) {
            watching("acde-idle", args.post(), |s| s.idle.as_ref(), |sink| crate::runtime::Idle::open().and_then(|idle| idle.watch(sink)));
        }
        Ok(Value::Undefined)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_detection_needs_the_app_s_grant() {
        clear();
        assert_eq!(idle_granted("idle").map_err(|e| e.code), Err(Some("NotAllowedError".to_owned())));
        adopt(true);
        assert!(idle_granted("watchIdle").is_ok());
        clear();
        assert!(idle_granted("idle").is_err(), "a cleared realm has no grant");
    }
}
