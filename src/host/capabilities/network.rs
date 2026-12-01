use std::cell::RefCell;

use crate::runtime::{NetCall, Networks};

use crate::host::bind;
use crate::host::binding::{Error, ErrorKind, Later, Value};

const NOT_GIVEN: &str = "acde.network: not given to this web";

thread_local! {
    static NETWORKS: RefCell<Option<Networks>> = const { RefCell::new(None) };
}

pub fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>, networks: Networks) {
    adopt(networks);
    let network = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, network, NETWORK);
    bind::set(scope, natives, "network", network.into());
}

pub(crate) fn adopt(networks: Networks) {
    NETWORKS.with(|n| *n.borrow_mut() = Some(networks));
}

fn networks() -> Result<Networks, Error> {
    NETWORKS.with(|n| n.borrow().clone()).ok_or_else(|| Error::new(ErrorKind::Error, NOT_GIVEN))
}

fn send(call: NetCall) -> Result<Value, Error> {
    let networks = networks()?;
    Ok(Value::Later(Later::new("acde-network", move || networks.call(call).map(Value::json_or_undefined).map_err(Error::reply))))
}

crate::host::binding::natives! { pub(crate) NETWORK:
    "state" => fn state(args) { send(NetCall::State) }
    "networks" => fn networks_of(args) { send(NetCall::Networks { scan: args.bool(0) }) }
    "connect" => fn connect(args) {
        let ssid = args.string(0);
        let password = if args.given(1) { Some(args.string(1)) } else { None };
        send(NetCall::Connect { ssid, password })
    }
    "activate" => fn activate(args) { send(NetCall::Activate { iface: args.string(0) }) }
    "disconnect" => fn disconnect(args) { send(NetCall::Disconnect { iface: args.string(0) }) }
    "setWifiEnabled" => fn set_wifi_enabled(args) { send(NetCall::SetWifiEnabled { on: args.bool(0) }) }
    "requestLocation" => fn request_location(args) { send(NetCall::RequestLocation) }
    "openSettings" => fn open_settings(args) { send(NetCall::OpenSettings { pane: args.string(0) }) }
    "watch" => fn watch(args) {
        let Some(callback) = args.callback(0) else {
            return Err(Error::new(ErrorKind::Type, "acde.network.watch: the callback is not a function"));
        };
        let networks = networks()?;
        let started = std::thread::Builder::new().name("acde-network".into()).spawn(move || {
            if let Err(e) = networks.listen(move |state| callback.call(vec![Value::Json(state)])) {
                log::warn!("acde.network.watch: {e}");
            }
        });
        started.map(|_| Value::Undefined).map_err(|e| Error::new(ErrorKind::Error, format!("acde.network.watch: {e}")))
    }
}
