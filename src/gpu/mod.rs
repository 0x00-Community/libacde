pub mod cache;
mod compositor;
#[cfg(target_os = "linux")]
pub mod egl;
#[allow(clippy::module_inception, reason = "gpu::gpu is the device registry the crate re-exports as gpu::*")]
mod gpu;

#[cfg(target_os = "linux")]
pub use crate::vello::{Backend, Device, Fence};
pub use crate::vello::{GpuImage, ImageSet};
pub use acde_scene::*;
pub use compositor::{Compositor, Offscreen};
pub use gpu::{ALLOW_CPU, Candidate, DeviceRequest, ErrorSink, Fits, Gpu, NAMED, adapters, allow_cpu, lock, set_error_sink, texture, webgpu_features};
pub use {kurbo, peniko, wgpu};

#[cfg(target_os = "linux")]
pub(crate) fn hal_uses(usage: wgpu::TextureUsages) -> wgpu::TextureUses {
    use wgpu::{TextureUsages as U, TextureUses as H};
    [
        (U::COPY_SRC, H::COPY_SRC),
        (U::COPY_DST, H::COPY_DST),
        (U::TEXTURE_BINDING, H::RESOURCE),
        (U::STORAGE_BINDING, H::STORAGE_READ_WRITE),
        (U::RENDER_ATTACHMENT, H::COLOR_TARGET),
    ]
    .into_iter()
    .filter(|(u, _)| usage.contains(*u))
    .fold(H::empty(), |all, (_, h)| all | h)
}

pub const BACKEND: wgpu::Backends = cfg_select! {
    windows => wgpu::Backends::DX12,
    target_os = "macos" => wgpu::Backends::METAL,
    _ => wgpu::Backends::VULKAN,
};
