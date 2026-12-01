mod battery;
#[cfg(target_os = "linux")]
mod gpu;
#[cfg(target_os = "macos")]
mod iokit;
mod processes;
#[cfg(target_os = "linux")]
mod system;
#[cfg(target_os = "linux")]
mod time;

pub use battery::Battery;
pub use processes::{ProcCall, Processes};
#[cfg(target_os = "linux")]
pub use system::{SysCall, system_call};
