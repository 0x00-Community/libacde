use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::runtime::{Bluetooths, BtCall};

use crate::host::bind;
use crate::host::binding::{Callback, Error, ErrorKind, Later, Value};

type Slot = Arc<Mutex<Option<Callback>>>;

#[derive(Default)]
struct State {
    bluetooth: Option<Bluetooths>,
    changed: Slot,
    pairing: Slot,
    wanted: Option<Arc<AtomicBool>>,
    watching: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn owner() -> u64 {
    u64::from(rustix::thread::gettid().as_raw_nonzero().get().unsigned_abs())
}

pub fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>, bluetooth: Bluetooths) {
    adopt(bluetooth);
    let object = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, object, BLUETOOTH);
    bind::set(scope, natives, "bluetooth", object.into());
}

pub(crate) fn adopt(bluetooth: Bluetooths) {
    STATE.with(|s| s.borrow_mut().bluetooth = Some(bluetooth));
}

pub fn clear() {
    let state = STATE.with(|s| std::mem::take(&mut *s.borrow_mut()));
    if let Some(wanted) = &state.wanted {
        wanted.store(false, Ordering::SeqCst);
    }
    if let Some(bluetooth) = &state.bluetooth {
        bluetooth.release(owner());
    }
    drop(state);
}

fn bluetooth() -> Result<Bluetooths, Error> {
    STATE.with(|s| s.borrow().bluetooth.clone()).ok_or_else(|| Error::new(ErrorKind::Error, "acde.bluetooth: not given to this web"))
}

fn send(call: BtCall) -> Result<Value, Error> {
    let bluetooth = bluetooth()?;
    Ok(Value::Later(Later::new("acde-bluetooth", move || bluetooth.call(call).map(Value::json_or_undefined).map_err(Error::reply))))
}

fn hold(slot: &Slot, callback: Option<Callback>) {
    *slot.lock().unwrap_or_else(PoisonError::into_inner) = callback;
}

fn deliver(slot: &Slot, value: serde_json::Value) -> bool {
    let callback = slot.lock().unwrap_or_else(PoisonError::into_inner).clone();
    callback.is_none_or(|callback| callback.call(vec![Value::Json(value)]))
}

fn spawn(what: &'static str, work: impl FnOnce() -> Result<(), String> + Send + 'static) -> Result<Value, Error> {
    let started = std::thread::Builder::new().name("acde-bluetooth".into()).spawn(move || {
        if let Err(e) = work() {
            log::warn!("acde.bluetooth.{what}: {e}");
        }
    });
    started.map_err(|e| Error::new(ErrorKind::Error, format!("acde.bluetooth.{what}: {e}")))?;
    Ok(Value::Undefined)
}

crate::host::binding::natives! { pub(crate) BLUETOOTH:
    "state" => fn state(args) { send(BtCall::State) }
    "setPowered" => fn set_powered(args) { send(BtCall::SetPowered { on: args.bool(0) }) }
    "setDiscoverable" => fn set_discoverable(args) {
        let on = args.bool(0);
        let timeout = args.given(1).then(|| args.u32(1));
        send(BtCall::SetDiscoverable { on, timeout })
    }
    "setName" => fn set_name(args) { send(BtCall::SetName { name: args.string(0) }) }
    "scan" => fn scan(args) { send(BtCall::Scan { on: args.bool(0), owner: owner() }) }
    "pair" => fn pair(args) { send(BtCall::Pair { id: args.string(0) }) }
    "answer" => fn answer(args) {
        let id = args.string(0);
        let accept = args.bool(1);
        let pin = args.text(2);
        send(BtCall::Answer { id, accept, pin })
    }
    "connect" => fn connect(args) { send(BtCall::Connect { id: args.string(0) }) }
    "disconnect" => fn disconnect(args) { send(BtCall::Disconnect { id: args.string(0) }) }
    "forget" => fn forget(args) { send(BtCall::Forget { id: args.string(0) }) }
    "setTrusted" => fn set_trusted(args) {
        let id = args.string(0);
        send(BtCall::SetTrusted { id, on: args.bool(1) })
    }
    "setBlocked" => fn set_blocked(args) {
        let id = args.string(0);
        send(BtCall::SetBlocked { id, on: args.bool(1) })
    }
    "rename" => fn rename(args) {
        let id = args.string(0);
        send(BtCall::Rename { id, name: args.string(1) })
    }
    "setOnLogin" => fn set_on_login(args) { send(BtCall::SetOnLogin { mode: args.string(0) }) }
    "watch" => fn watch(args) {
        let Some(callback) = args.callback(0) else {
            return Err(Error::new(ErrorKind::Type, "acde.bluetooth.watch: the callback is not a function"));
        };
        let bluetooth = bluetooth()?;
        let (changed, start) = STATE.with(|s| {
            let mut s = s.borrow_mut();
            hold(&s.changed, Some(callback));
            (s.changed.clone(), !std::mem::replace(&mut s.watching, true))
        });
        if !start {
            return Ok(Value::Undefined);
        }
        spawn("watch", move || bluetooth.listen(move |state| deliver(&changed, state)))
    }
    "pairing" => fn pairing(args) {
        let callback = args.callback(0);
        let bluetooth = bluetooth()?;
        let on = callback.is_some();
        let (slot, wanted, fresh) = STATE.with(|s| {
            let mut s = s.borrow_mut();
            hold(&s.pairing, callback);
            let slot = s.pairing.clone();
            match &s.wanted {
                Some(wanted) => (slot, wanted.clone(), false),
                None => {
                    let wanted = Arc::new(AtomicBool::new(false));
                    s.wanted = Some(wanted.clone());
                    (slot, wanted, true)
                }
            }
        });
        wanted.store(on, Ordering::SeqCst);
        if !fresh {
            return Ok(Value::Undefined);
        }
        spawn("pairing", move || {
            bluetooth.pairing(move |request| {
                if !wanted.load(Ordering::SeqCst) {
                    return Some(false);
                }
                deliver(&slot, request).then_some(true)
            })
        })
    }
}
