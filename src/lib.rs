extern crate alloc;

#[cfg(all(feature = "engine-v8", feature = "engine-j8"))]
compile_error!("libacde runs one engine: enable engine-j8 (the default here) or engine-v8, not both");
#[cfg(not(any(feature = "engine-v8", feature = "engine-j8")))]
compile_error!("libacde needs an engine: enable engine-j8 (the default here) or engine-v8");

mod ffi;
pub mod gpu;
mod host;
pub mod icons;
pub mod log;
pub mod media;
#[cfg(target_os = "macos")]
pub mod memory;
pub mod model;
pub mod napi;
pub mod render;
pub mod runtime;
pub mod storage;
pub mod terminal;
pub mod vello;
pub mod webgl;

pub use acde_scene as scene;
pub use ffi::*;
pub use host::*;
#[cfg(feature = "engine-v8")]
pub use v8;
