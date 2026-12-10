#[cfg(target_os = "linux")]
mod atspi;
#[cfg(target_os = "linux")]
mod bluetooth;
#[cfg(target_os = "linux")]
mod bus;
pub mod channel;
#[cfg(windows)]
mod conpty;
#[cfg(target_os = "linux")]
mod dbus;
#[cfg(target_os = "linux")]
mod devices;
pub mod devtools;
mod failure;
#[cfg(target_os = "linux")]
mod fcitx;
mod fetch;
pub(crate) mod fs;
#[cfg(target_os = "linux")]
mod greetd;
mod http;
#[cfg(target_os = "linux")]
mod idle;
mod js;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod machine;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod network;
#[cfg(target_os = "linux")]
mod office;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "linux")]
pub mod power;
mod proxy;
#[cfg(unix)]
mod pty;
mod rt;
#[cfg(target_os = "linux")]
mod sound;
mod sync;
mod terminal;
pub mod time_zone;
#[cfg(target_os = "linux")]
mod voice;
#[cfg(target_os = "linux")]
mod wakelock;
#[cfg(target_os = "linux")]
mod xkb;
#[cfg(target_os = "linux")]
pub use atspi::Accessibility;
#[cfg(target_os = "linux")]
pub use bluetooth::{Bluetooths, BtCall};
#[cfg(target_os = "linux")]
pub use bus::DesktopBus;
#[cfg(target_os = "linux")]
pub use devices::{DevCall, Devices, Topic};
pub use devtools::{GUEST_KEY, dev_mode, managed};
#[cfg(target_os = "linux")]
pub use fcitx::{Fcitx, ImeController, ImeEntry, ImeGroup, ime_apply, ime_catalog, ime_state};
pub use fetch::{
    BLOCKED, Deliver, Destination as FetchDestination, Dial, Event as FetchEvent, FetchClient, Found as FetchFound, Held as FetchHeld, MediaReader,
    MediaResource, Mode as FetchMode, NETWORK_ERROR, OPAQUE_MAX_BYTES, PIECES_IN_FLIGHT, Patience as FetchPatience, Piece, Policy as FetchPolicy,
    Pool as FetchPool, Redirect as FetchRedirect, Sent, Served as FetchServed, Share as FetchShare, Space as AddressSpace, Tainting, Upload, pieces,
};
pub(crate) use fetch::{Chunks, forbidden_header, is_loopback_name, is_token, space as address_space};
#[cfg(unix)]
pub use fs::hand_fds;
pub use fs::{Dropped, EntryKind, Files, Finder, FsCall, FsError, FsReply, LentFile, LentRoot, MAX_CHUNK, Opened, Outgoing, PickedFolders, Range, Workspace};
#[cfg(target_os = "linux")]
pub use greetd::{GreetUser, Greetd};
#[cfg(target_os = "linux")]
pub use idle::Idle;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use machine::{Battery, ProcCall, Processes, SysCall, system_call};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use network::{NetCall, Networks};
#[cfg(target_os = "linux")]
pub use office::{OfficeCall, OfficeService};
#[cfg(target_os = "linux")]
pub use portal::{Appearance, Filter as PortalFilter, choose_folder, open_files, save_file};
#[cfg(target_os = "linux")]
pub use power::{Power, PowerCall, backlight_brightness};
pub use proxy::backend_variables as backend_proxy_variables;
pub(crate) use rt::spawn;
#[cfg(target_os = "linux")]
pub(crate) use sound::pw_context;
#[cfg(target_os = "linux")]
pub use sound::{SoundCall, Sounds};
pub use terminal::Terminals;
#[cfg(target_os = "linux")]
pub use voice::Voice;
#[cfg(target_os = "linux")]
pub use wakelock::WakeLock;
#[cfg(target_os = "linux")]
pub use xkb::XkbCatalog;

use napi::{Error, Result, Status};
use serde_json::json;

#[cfg(target_os = "linux")]
pub fn bad_request(message: impl std::fmt::Display) -> String {
    json!({ "code": "bad_request", "message": message.to_string() }).to_string()
}

fn failure(code: &str, message: &str) -> Error {
    Error::new(Status::GenericFailure, json!({"code":code,"message":message}).to_string())
}

#[cfg(target_os = "linux")]
fn unix_now() -> std::time::Duration {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default()
}

#[cfg(target_os = "linux")]
fn state_file(name: &str) -> Option<std::path::PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| std::path::Path::new(&home).join(".local/state")))?;
    Some(state.join("acde").join(name))
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    rt::blocking(work).await.map_err(|_| failure("native_task_failed", "native task did not complete; query the original operation"))?
}

#[cfg(all(test, target_os = "linux"))]
struct PrivateBus {
    daemon: std::process::Child,
    pub(crate) address: String,
    pub(crate) dir: crate::storage::testing::TempDir,
}

#[cfg(all(test, target_os = "linux"))]
impl Drop for PrivateBus {
    fn drop(&mut self) {
        _ = self.daemon.kill();
        _ = self.daemon.wait();
    }
}

#[cfg(all(test, target_os = "linux"))]
fn private_bus(name: &str) -> PrivateBus {
    use std::io::BufRead;
    let dir = crate::storage::testing::TempDir::new(name);
    let config = dir.0.join("bus.conf");
    let policy = "<policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/></policy>";
    // an AppArmor-built daemon asks the kernel about every message, which fails in a read-only sandbox
    let apparmor = "<apparmor mode=\"disabled\"/>";
    let listen = format!("<listen>unix:dir={}</listen>", dir.0.display());
    std::fs::write(&config, format!("<busconfig><type>session</type>{listen}<auth>EXTERNAL</auth>{apparmor}{policy}</busconfig>"))
        .expect("a configuration for the test D-Bus daemon");
    let daemon = std::process::Command::new("dbus-daemon")
        .arg(format!("--config-file={}", config.display()))
        .arg("--print-address")
        .arg("--nofork")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("dbus-daemon is required for Linux D-Bus tests");
    let mut bus = PrivateBus { daemon, address: String::new(), dir };
    let stdout = bus.daemon.stdout.take().expect("the daemon address pipe");
    std::io::BufReader::new(stdout).read_line(&mut bus.address).expect("read the D-Bus daemon address");
    bus.address = bus.address.trim().to_owned();
    assert!(!bus.address.is_empty(), "dbus-daemon printed no address");
    bus
}
