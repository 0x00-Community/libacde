pub(crate) mod fs;
pub(crate) mod hardware;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod network;
#[cfg(target_os = "linux")]
pub(crate) mod office;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod processes;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod system;
pub(crate) mod terminal;
