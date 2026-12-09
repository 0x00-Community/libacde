mod activation;
pub(crate) mod app_backend;
mod audio;
mod backend;
pub mod binding;
mod bundle;
mod capabilities;
mod capture;
mod child;
#[allow(dead_code)]
mod code_cache;
pub(crate) mod codecs;
mod compression;
mod crypto;
mod device;
mod dom;
mod drags;
mod encoding;
mod family;
mod gpuwatch;
#[allow(clippy::module_inception, reason = "host::host is the natives of the page's `host` object, called as host::host::* across the crate")]
mod host;
mod iframe;
pub mod ink;
mod inspector;

mod j8web;
mod languages;

mod launcher;
mod modules;
mod offload;
pub(crate) mod origin;
mod package_graph;
mod picker;
mod platform;
#[allow(dead_code)]
pub(crate) mod realm;
mod rt;
pub(crate) mod schemes;
mod sealed;
mod storage;
mod surface;
mod sys;
mod web;
mod webgl;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod webgpu;
mod webnative;
mod worker;

pub use platform::{ClipboardFilesReply, Display, Headless, Input, InputSink, Platform, Portal, Shared, Window};
pub use sys::Entry;
pub use webnative::event_value;

pub const API_LEVEL: u32 = api_level(include_str!("../../acde-api/api-level"));

const fn api_level(source: &str) -> u32 {
    let bytes = source.as_bytes();
    let (mut i, mut level, mut digits) = (0, 0u32, 0);
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            level = level * 10 + (bytes[i] - b'0') as u32;
            digits += 1;
        } else if digits > 0 {
            break;
        }
        i += 1;
    }
    assert!(level > 0, "acde-api/api-level holds no positive contract level");
    level
}

pub fn version(program: &str) -> String {
    program_version(program, env!("CARGO_PKG_VERSION"))
}

pub fn program_version(program: &str, version: &str) -> String {
    format!("{program} {version} (contract level {API_LEVEL})")
}

pub fn start(entry: Entry, args: &[String], platform: Shared) -> i32 {
    sys::start(entry, args, platform)
}

pub fn common(args: &[String], platform: &Shared) -> Option<i32> {
    Some(match args.get(1).map(String::as_str) {
        Some("run") if args.len() > 2 => start(Entry::Script(args[2].clone()), &args[3..], platform.clone()),
        Some("desktops" | "sessions" | "applications" | "open") => start(Entry::Broker, &args[1..], platform.clone()),
        _ => return None,
    })
}

pub fn exit(code: i32) -> ! {
    child::stop_all();
    crate::terminal::close_all();
    crate::storage::flush_all();
    code_cache::flush();
    crate::log::flush();
    leave(code)
}

#[cfg(unix)]
fn leave(code: i32) -> ! {
    use std::io::Write;
    _ = std::io::stdout().flush();
    unsafe { libc::_exit(code) }
}

#[cfg(not(unix))]
fn leave(code: i32) -> ! {
    std::process::exit(code)
}
