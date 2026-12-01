#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod location;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "linux")]
use linux::{Nm as Backend, open_settings, request_location};
#[cfg(target_os = "macos")]
use macos::{Mac as Backend, open_settings, request_location};

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use crate::runtime::sync::Locked;

const SETTLE: Duration = Duration::from_millis(250);

pub enum NetCall {
    State,
    Networks { scan: bool },
    Connect { ssid: String, password: Option<String> },
    Activate { iface: String },
    Disconnect { iface: String },
    SetWifiEnabled { on: bool },
    RequestLocation,
    OpenSettings { pane: String },
}

type NetSink = Box<dyn Fn(Value) -> bool + Send>;

#[derive(Default)]
struct Hub {
    backend: Option<Backend>,
    sinks: Vec<NetSink>,
    watching: bool,
}

#[derive(Clone, Default)]
pub struct Networks {
    hub: Arc<Mutex<Hub>>,
}

impl Networks {
    fn backend(&self) -> Result<Backend, String> {
        let mut hub = self.hub.locked();
        if let Some(backend) = &hub.backend {
            return Ok(backend.clone());
        }
        let backend = Backend::open().map_err(|e| e.reason)?;
        hub.backend = Some(backend.clone());
        Ok(backend)
    }

    pub fn call(&self, call: NetCall) -> Result<Value, String> {
        match call {
            NetCall::RequestLocation => request_location().map_err(|e| e.reason),
            NetCall::OpenSettings { pane } => open_settings(&pane).map_err(|e| e.reason),
            call => self.backend()?.call(call).map_err(|e| e.reason),
        }
    }

    pub fn listen(&self, sink: impl Fn(Value) -> bool + Send + 'static) -> Result<(), String> {
        let backend = self.backend()?;
        let start = {
            let mut hub = self.hub.locked();
            hub.sinks.push(Box::new(sink));
            !std::mem::replace(&mut hub.watching, true)
        };
        if !start {
            return Ok(());
        }
        let hub = Arc::downgrade(&self.hub);
        backend
            .start_watching(move |state| {
                if let Some(hub) = hub.upgrade() {
                    hub.locked().sinks.retain(|sink| sink(state.clone()));
                }
            })
            .map_err(|e| {
                self.hub.locked().watching = false;
                e.reason
            })
    }
}
