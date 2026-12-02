mod audio;
mod backend;
#[cfg(windows)]
mod backends;
#[cfg(feature = "engine-v8")]
mod bind;
pub mod binding;
mod bundle;
mod capabilities;
mod capture;
mod child;
#[cfg_attr(not(feature = "engine-v8"), allow(dead_code))]
mod code_cache;
pub(crate) mod codecs;
mod compression;
#[cfg(feature = "engine-v8")]
mod crypto;
mod device;
mod dom;
mod encoding;
#[cfg(feature = "engine-v8")]
mod engine;
#[cfg(feature = "engine-v8")]
mod envelope;
mod gpuwatch;
mod host;
mod iframe;
pub mod ink;
mod inspector;
#[cfg(feature = "engine-j8")]
mod j8web;
mod languages;
#[cfg(feature = "engine-j8")]
mod launcher;
mod modules;
#[cfg(feature = "engine-v8")]
mod napi;
mod offload;
mod package_graph;
mod picker;
mod platform;
#[cfg(feature = "engine-v8")]
mod profile;
#[cfg_attr(feature = "engine-j8", allow(dead_code))]
pub(crate) mod realm;
mod rt;
pub(crate) mod schemes;
mod storage;
mod surface;
mod sys;
mod web;
mod webgl;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod webgpu;
mod webnative;
mod worker;
#[cfg(feature = "engine-v8")]
mod world;

#[cfg(feature = "engine-v8")]
pub use bind::*;
#[cfg(feature = "engine-v8")]
pub use offload::{failure, run as offload};
pub use platform::{ClipboardFilesReply, Display, Headless, Input, InputSink, Platform, Portal, Shared, Window};
#[cfg(feature = "engine-v8")]
pub use rt::{Msg, current};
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
