use std::ffi::c_void;
use std::num::NonZeroU32;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd};
use std::sync::{Arc, Mutex};

use glow::HasContext;
use wgpu::hal::gles::Api as Gles;

use crate::gpu::Dmabuf;

type Display = *mut c_void;
type Image = *mut c_void;
type Sync = *mut c_void;

type CreateImage = unsafe extern "system" fn(Display, *mut c_void, u32, *mut c_void, *const i32) -> Image;
type DestroyImage = unsafe extern "system" fn(Display, Image) -> u32;
type QueryModifiers = unsafe extern "system" fn(Display, i32, i32, *mut u64, *mut u32, *mut i32) -> u32;
type CreateSync = unsafe extern "system" fn(Display, u32, *const i32) -> Sync;
type DestroySync = unsafe extern "system" fn(Display, Sync) -> u32;
type WaitSync = unsafe extern "system" fn(Display, Sync, i32) -> i32;
type DupFence = unsafe extern "system" fn(Display, Sync) -> i32;
type TargetStorage = unsafe extern "system" fn(u32, Image, *const i32);
type TargetTexture = unsafe extern "system" fn(u32, Image);

const NONE: i32 = 0x3038;
const WIDTH: i32 = 0x3057;
const HEIGHT: i32 = 0x3056;
const LINUX_DMA_BUF: u32 = 0x3270;
const FOURCC: i32 = 0x3271;
const PLANE0_FD: i32 = 0x3272;
const PLANE0_OFFSET: i32 = 0x3273;
const PLANE0_PITCH: i32 = 0x3274;
const PLANE0_MODIFIER_LO: i32 = 0x3443;
const PLANE0_MODIFIER_HI: i32 = 0x3444;
const NATIVE_FENCE: u32 = 0x3144;
const NATIVE_FENCE_FD: i32 = 0x3145;
const NO_NATIVE_FENCE_FD: i32 = -1;
const MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

pub const DRM_FORMAT_ABGR8888: u32 = u32::from_le_bytes(*b"AB24");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modifier {
    pub modifier: u64,
    pub external_only: bool,
}

#[derive(Clone, Copy)]
struct Fences {
    create: CreateSync,
    destroy: DestroySync,
    wait: WaitSync,
    dup: DupFence,
}

type Pending = Arc<Mutex<Vec<(u32, usize)>>>;

pub struct Egl {
    device: wgpu::Device,
    display: usize,
    create_image: CreateImage,
    destroy_image: DestroyImage,
    query_modifiers: Option<QueryModifiers>,
    fences: Option<Fences>,
    target_storage: Option<TargetStorage>,
    target_texture: TargetTexture,
    pending: Pending,
}

unsafe fn function<F: Copy>(egl: &khronos_egl::DynamicInstance<khronos_egl::EGL1_4>, name: &str) -> Option<F> {
    let found = egl.get_proc_address(name)?;
    Some(unsafe { std::mem::transmute_copy::<extern "system" fn(), F>(&found) })
}

impl Egl {
    pub fn new(device: &wgpu::Device) -> Result<Self, String> {
        let hal = unsafe { device.as_hal::<Gles>() }.ok_or("not an OpenGL ES device")?;
        let context = hal.context();
        let egl = context.egl_instance().ok_or("the OpenGL ES device has no EGL context of its own")?;
        let display = *context.raw_display().ok_or("the OpenGL ES device has no EGL display")?;
        let egl_extensions =
            egl.query_string(Some(display), khronos_egl::EXTENSIONS).map_err(|e| format!("EGL extensions: {e}"))?.to_string_lossy().into_owned();
        let has = |name: &str| egl_extensions.split_whitespace().any(|e| e == name);
        let gl_has = |name: &str| context.lock().supported_extensions().contains(name);
        let missing: Vec<&str> = [("EGL_EXT_image_dma_buf_import", has("EGL_EXT_image_dma_buf_import")), ("GL_OES_EGL_image", gl_has("GL_OES_EGL_image"))]
            .into_iter()
            .filter_map(|(name, present)| (!present).then_some(name))
            .collect();
        if !missing.is_empty() {
            return Err(format!("EGL dma-buf import needs {}", missing.join(", ")));
        }
        unsafe {
            let fences = if has("EGL_ANDROID_native_fence_sync") && has("EGL_KHR_wait_sync") {
                match (
                    function(egl, "eglCreateSyncKHR"),
                    function(egl, "eglDestroySyncKHR"),
                    function(egl, "eglWaitSyncKHR"),
                    function(egl, "eglDupNativeFenceFDANDROID"),
                ) {
                    (Some(create), Some(destroy), Some(wait), Some(dup)) => Some(Fences { create, destroy, wait, dup }),
                    _ => None,
                }
            } else {
                None
            };
            Ok(Self {
                device: device.clone(),
                display: display.as_ptr() as usize,
                create_image: function(egl, "eglCreateImageKHR").ok_or("no eglCreateImageKHR")?,
                destroy_image: function(egl, "eglDestroyImageKHR").ok_or("no eglDestroyImageKHR")?,
                query_modifiers: has("EGL_EXT_image_dma_buf_import_modifiers").then(|| function(egl, "eglQueryDmaBufModifiersEXT")).flatten(),
                fences,
                target_storage: gl_has("GL_EXT_EGL_image_storage").then(|| function(egl, "glEGLImageTargetTexStorageEXT")).flatten(),
                target_texture: function(egl, "glEGLImageTargetTexture2DOES").ok_or("no glEGLImageTargetTexture2DOES")?,
                pending: Pending::default(),
            })
        }
    }

    pub fn fences(&self) -> bool {
        self.fences.is_some()
    }

    pub fn storage(&self) -> bool {
        self.target_storage.is_some()
    }

    fn display(&self) -> Display {
        self.display as Display
    }

    fn modifiers_ext(&self) -> bool {
        self.query_modifiers.is_some()
    }

    pub fn modifiers(&self, fourcc: u32) -> Vec<Modifier> {
        let linear = vec![Modifier { modifier: Dmabuf::LINEAR, external_only: false }];
        let Some(query) = self.query_modifiers else { return linear };
        let mut count = 0;
        if unsafe { query(self.display(), fourcc as i32, 0, std::ptr::null_mut(), std::ptr::null_mut(), &mut count) } == 0 || count <= 0 {
            return linear;
        }
        let mut modifiers = vec![0u64; count as usize];
        let mut external = vec![0u32; count as usize];
        if unsafe { query(self.display(), fourcc as i32, count, modifiers.as_mut_ptr(), external.as_mut_ptr(), &mut count) } == 0 {
            return linear;
        }
        modifiers
            .into_iter()
            .zip(external)
            .take(count.max(0) as usize)
            .map(|(modifier, external)| Modifier { modifier, external_only: external != 0 })
            .collect()
    }

    fn with_gl<R>(&self, work: impl FnOnce(&glow::Context) -> R) -> Option<R> {
        let hal = unsafe { self.device.as_hal::<Gles>() }?;
        let gl = hal.context().lock();
        self.collect(&gl);
        Some(work(&gl))
    }

    fn collect(&self, gl: &glow::Context) {
        let gone = std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()));
        for (texture, image) in gone {
            if let Some(name) = NonZeroU32::new(texture) {
                unsafe { gl.delete_texture(glow::NativeTexture(name)) };
            }
            unsafe { (self.destroy_image)(self.display(), image as Image) };
        }
    }

    fn attributes(&self, dmabuf: &Dmabuf<'_>, fourcc: u32, (width, height): (u32, u32)) -> Result<Vec<i32>, String> {
        let int = |n: u32| i32::try_from(n).map_err(|_| format!("{n} does not fit an EGL attribute"));
        let mut attributes = vec![
            WIDTH,
            int(width)?,
            HEIGHT,
            int(height)?,
            FOURCC,
            fourcc as i32,
            PLANE0_FD,
            dmabuf.fd.as_raw_fd(),
            PLANE0_OFFSET,
            int(dmabuf.offset)?,
            PLANE0_PITCH,
            int(dmabuf.stride)?,
        ];
        match dmabuf.modifier {
            MOD_INVALID => {}
            Dmabuf::LINEAR if !self.modifiers_ext() => {}
            modifier if !self.modifiers_ext() => return Err(format!("modifier {modifier:#x} without EGL_EXT_image_dma_buf_import_modifiers")),
            modifier => attributes.extend([PLANE0_MODIFIER_LO, modifier as u32 as i32, PLANE0_MODIFIER_HI, (modifier >> 32) as u32 as i32]),
        }
        attributes.push(NONE);
        Ok(attributes)
    }

    pub fn import(&self, dmabuf: Dmabuf<'_>, fourcc: u32, size: (u32, u32), usage: wgpu::TextureUsages) -> Result<wgpu::Texture, String> {
        let storage = usage.contains(wgpu::TextureUsages::STORAGE_BINDING);
        if storage && self.target_storage.is_none() {
            return Err("a storage texture from a dma-buf needs GL_EXT_EGL_image_storage".into());
        }
        fits(&dmabuf, fourcc, size)?;
        let attributes = self.attributes(&dmabuf, fourcc, size)?;
        let image = unsafe { (self.create_image)(self.display(), std::ptr::null_mut(), LINUX_DMA_BUF, std::ptr::null_mut(), attributes.as_ptr()) };
        if image.is_null() {
            return Err(format!("eglCreateImageKHR refused the dma-buf ({fourcc:#x}, modifier {:#x})", dmabuf.modifier));
        }
        let bound = self.with_gl(|gl| self.bind(gl, image, usage)).unwrap_or_else(|| Err("the OpenGL ES device is gone".into()));
        let name = match bound {
            Ok(name) => name,
            Err(e) => {
                unsafe { (self.destroy_image)(self.display(), image) };
                return Err(e);
            }
        };
        Ok(self.wrap(name, image, size, usage))
    }

    fn bind(&self, gl: &glow::Context, image: Image, usage: wgpu::TextureUsages) -> Result<NonZeroU32, String> {
        unsafe {
            for _ in 0..8 {
                if gl.get_error() == glow::NO_ERROR {
                    break;
                }
            }
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            match self.target_storage {
                Some(target) => target(glow::TEXTURE_2D, image, std::ptr::null()),
                None => (self.target_texture)(glow::TEXTURE_2D, image),
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            let error = gl.get_error();
            let complete = error == glow::NO_ERROR && (!usage.contains(wgpu::TextureUsages::RENDER_ATTACHMENT) || Self::renders(gl, texture));
            if !complete {
                gl.delete_texture(texture);
                return Err(if error != glow::NO_ERROR {
                    format!("binding the EGLImage to a texture: GL error {error:#x}")
                } else {
                    "the imported dma-buf is not a complete framebuffer".into()
                });
            }
            Ok(texture.0)
        }
    }

    unsafe fn renders(gl: &glow::Context, texture: glow::NativeTexture) -> bool {
        unsafe {
            let Ok(framebuffer) = gl.create_framebuffer() else { return false };
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.delete_framebuffer(framebuffer);
            status == glow::FRAMEBUFFER_COMPLETE
        }
    }

    fn wrap(&self, name: NonZeroU32, image: Image, (width, height): (u32, u32), usage: wgpu::TextureUsages) -> wgpu::Texture {
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let hal_desc = wgpu::hal::TextureDescriptor {
            label: Some("acde dma-buf"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: crate::gpu::hal_uses(usage),
            memory_flags: wgpu::hal::MemoryFlags::empty(),
            view_formats: vec![],
        };
        let pending = self.pending.clone();
        let image = image as usize;
        let release: wgpu::hal::DropCallback = Box::new(move || pending.lock().unwrap_or_else(|e| e.into_inner()).push((name.get(), image)));
        unsafe {
            let hal_texture = self.device.as_hal::<Gles>().map(|hal| hal.texture_from_raw(name, &hal_desc, Some(release)));
            let hal_texture = hal_texture.expect("the OpenGL ES device that bound the texture");
            let desc = wgpu::TextureDescriptor {
                label: Some("acde dma-buf"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            };
            self.device.create_texture_from_hal::<Gles>(hal_texture, &desc, wgpu::TextureUses::UNINITIALIZED)
        }
    }

    pub fn wait(&self, sync_file: OwnedFd) -> Result<(), OwnedFd> {
        let Some(fences) = self.fences else { return Err(sync_file) };
        let Ok(given) = sync_file.try_clone() else { return Err(sync_file) };
        let waited = self.with_gl(|_| unsafe {
            let attributes = [NATIVE_FENCE_FD, given.as_raw_fd(), NONE];
            let sync = (fences.create)(self.display(), NATIVE_FENCE, attributes.as_ptr());
            if sync.is_null() {
                return false;
            }
            let _ = given.into_raw_fd();
            let waited = (fences.wait)(self.display(), sync, 0) != 0;
            (fences.destroy)(self.display(), sync);
            waited
        });
        if waited == Some(true) { Ok(()) } else { Err(sync_file) }
    }

    pub fn signal(&self) -> Option<OwnedFd> {
        let fences = self.fences?;
        self.with_gl(|gl| unsafe {
            let attributes = [NATIVE_FENCE_FD, NO_NATIVE_FENCE_FD, NONE];
            let sync = (fences.create)(self.display(), NATIVE_FENCE, attributes.as_ptr());
            if sync.is_null() {
                return None;
            }
            gl.flush();
            let fd = (fences.dup)(self.display(), sync);
            (fences.destroy)(self.display(), sync);
            (fd >= 0).then(|| OwnedFd::from_raw_fd(fd))
        })
        .flatten()
    }
}

impl Drop for Egl {
    fn drop(&mut self) {
        self.with_gl(|_| ());
    }
}

/// A linear dma-buf shorter than its last row would be imported by a driver that maps it lazily
/// (llvmpipe), and the first draw would fault, so its length is checked before EGL sees it.
fn fits(dmabuf: &Dmabuf<'_>, fourcc: u32, (width, height): (u32, u32)) -> Result<(), String> {
    let bytes_per_pixel = match fourcc {
        DRM_FORMAT_ABGR8888 => 4,
        _ => return Ok(()),
    };
    if dmabuf.modifier != Dmabuf::LINEAR || width == 0 || height == 0 {
        return Ok(());
    }
    let row = u64::from(width) * bytes_per_pixel;
    if u64::from(dmabuf.stride) < row {
        return Err(format!("the dma-buf's stride {} is shorter than a row of {width} pixels", dmabuf.stride));
    }
    let needed = u64::from(dmabuf.offset) + u64::from(dmabuf.stride) * u64::from(height - 1) + row;
    // the length of a dma-buf is what seeking to its end gives; a file that cannot seek is left to the driver
    let Ok(length) = rustix::fs::seek(dmabuf.fd, rustix::fs::SeekFrom::End(0)) else { return Ok(()) };
    if length < needed {
        return Err(format!("the dma-buf holds {length} bytes, a {width}x{height} image needs {needed}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (64, 64);

    fn memfd(length: u64) -> OwnedFd {
        let file = rustix::fs::memfd_create("a dma-buf stand-in", rustix::fs::MemfdFlags::CLOEXEC).expect("a memfd");
        rustix::fs::ftruncate(&file, length).expect("its length");
        file
    }

    fn linear(fd: &OwnedFd, offset: u32, stride: u32) -> Dmabuf<'_> {
        Dmabuf { fd: std::os::fd::AsFd::as_fd(fd), offset, stride, modifier: Dmabuf::LINEAR }
    }

    #[test]
    fn a_linear_dma_buf_must_hold_its_last_row() {
        let exact = memfd(u64::from(SIZE.0 * SIZE.1 * 4));
        assert!(fits(&linear(&exact, 0, SIZE.0 * 4), DRM_FORMAT_ABGR8888, SIZE).is_ok());
        assert!(fits(&linear(&exact, 4, SIZE.0 * 4), DRM_FORMAT_ABGR8888, SIZE).is_err(), "an offset pushes the last row past the end");
        let padded = memfd(u64::from(SIZE.0 * 8 * (SIZE.1 - 1) + SIZE.0 * 4));
        assert!(fits(&linear(&padded, 0, SIZE.0 * 8), DRM_FORMAT_ABGR8888, SIZE).is_ok(), "the last row needs no padding after it");
        assert!(fits(&linear(&memfd(0), 0, SIZE.0 * 4), DRM_FORMAT_ABGR8888, SIZE).is_err());
        assert!(fits(&linear(&exact, 0, SIZE.0 * 4 - 1), DRM_FORMAT_ABGR8888, SIZE).is_err(), "a stride shorter than a row");
    }

    #[test]
    fn only_linear_layouts_of_known_formats_are_measured() {
        let empty = memfd(0);
        let tiled = Dmabuf { modifier: 0x0100_0000_0000_0001, ..linear(&empty, 0, SIZE.0 * 4) };
        assert!(fits(&tiled, DRM_FORMAT_ABGR8888, SIZE).is_ok());
        assert!(fits(&linear(&empty, 0, SIZE.0 * 4), u32::from_le_bytes(*b"NV12"), SIZE).is_ok());
    }

    fn gles() -> (wgpu::Device, wgpu::Queue) {
        let base = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::GL, ..base });
        let adapter = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::GL)).into_iter().next().expect("an OpenGL ES adapter");
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("an OpenGL ES device")
    }

    fn painted(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> [u8; 4] {
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(SIZE.0 * SIZE.1 * 4),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let attachment = wgpu::RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::RED), store: wgpu::StoreOp::Store },
        };
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor { color_attachments: &[Some(attachment)], ..Default::default() }));
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIZE.0 * 4), rows_per_image: None };
        let extent = wgpu::Extent3d { width: SIZE.0, height: SIZE.1, depth_or_array_layers: 1 };
        encoder.copy_texture_to_buffer(texture.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buffer, layout }, extent);
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).expect("the copy");
        let bytes = buffer.slice(..4).get_mapped_range().expect("the mapped copy");
        [bytes[0], bytes[1], bytes[2], bytes[3]]
    }

    #[test]
    #[ignore = "requires Vulkan dma-buf export and EGL native fence sync"]
    fn a_vulkan_dma_buf_imports_renders_and_signals_a_fence_that_can_be_waited_for() {
        let vulkan = crate::vello::Device::exporting();
        let (_kept, exported) = crate::vello::Exported::texture(&vulkan.device, SIZE).expect("an exported image");
        let (device, queue) = gles();
        let egl = Egl::new(&device).expect("EGL dma-buf import");
        assert!(egl.modifiers(DRM_FORMAT_ABGR8888).iter().any(|m| m.modifier == Dmabuf::LINEAR && !m.external_only), "linear ABGR8888 imports");
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        let texture = egl.import(exported.dmabuf(), DRM_FORMAT_ABGR8888, SIZE, usage).expect("the dma-buf as a render target");
        assert_eq!(painted(&device, &queue, &texture), [255, 0, 0, 255]);
        let fence = egl.signal().expect("a native fence (EGL_ANDROID_native_fence_sync)");
        let mut fds = [rustix::event::PollFd::new(&fence, rustix::event::PollFlags::IN)];
        assert_eq!(rustix::event::poll(&mut fds, Some(&rustix::event::Timespec { tv_sec: 5, tv_nsec: 0 })).ok(), Some(1), "the fence signals");
        assert!(egl.wait(fence).is_ok(), "the GPU waits for a sync_file");
        drop(texture);
        drop(egl);
    }

    #[test]
    fn a_dma_buf_that_cannot_be_imported_is_an_error() {
        let (device, _queue) = gles();
        let egl = Egl::new(&device).expect("EGL dma-buf import");
        let file = rustix::fs::memfd_create("not a dma-buf", rustix::fs::MemfdFlags::CLOEXEC).expect("a memfd");
        let dmabuf = Dmabuf { fd: std::os::fd::AsFd::as_fd(&file), offset: 0, stride: SIZE.0 * 4, modifier: Dmabuf::LINEAR };
        assert!(egl.import(dmabuf, DRM_FORMAT_ABGR8888, SIZE, wgpu::TextureUsages::TEXTURE_BINDING).is_err());
    }
}
