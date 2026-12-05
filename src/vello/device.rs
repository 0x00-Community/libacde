use std::os::fd::{AsFd, AsRawFd, FromRawFd, IntoRawFd, OwnedFd};
use std::path::Path;

use std::sync::Arc;

use crate::gpu::DeviceRequest;
use crate::gpu::Dmabuf;
use crate::gpu::Gpu;
use crate::gpu::egl::{DRM_FORMAT_ABGR8888, Egl};

use ash::vk;
use wgpu::hal::vulkan::Api as Vk;

const EXTENSIONS: [&std::ffi::CStr; 4] = [
    ash::khr::external_memory_fd::NAME,
    ash::ext::external_memory_dma_buf::NAME,
    ash::ext::image_drm_format_modifier::NAME,
    ash::khr::external_semaphore_fd::NAME,
];

const SEMAPHORES: usize = 8;
const WAITS: usize = 64;

#[derive(Clone, Copy)]
pub enum Fence {
    Vulkan(vk::Semaphore),
    Gles,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Vulkan,
    Gles,
}

impl Backend {
    fn wgpu(self) -> wgpu::Backends {
        match self {
            Backend::Vulkan => wgpu::Backends::VULKAN,
            Backend::Gles => wgpu::Backends::GL,
        }
    }
}

type Opened = (wgpu::Device, wgpu::Queue, &'static str);

pub struct Device {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub info: wgpu::AdapterInfo,
    pub backend: Backend,
    pub tier: &'static str,
    downlevel: wgpu::DownlevelCapabilities,
    vello: Result<(), String>,
    signals: Signals,
    egl: Result<Egl, String>,
}

#[derive(Clone)]
pub(crate) struct Facts {
    backend: Backend,
    tier: &'static str,
    downlevel: wgpu::DownlevelCapabilities,
    vello: Result<(), String>,
}

impl Facts {
    pub(crate) fn tier(&self) -> &'static str {
        self.tier
    }
}

pub struct Signals {
    device: wgpu::Device,
    queue: wgpu::Queue,
    semaphores: Vec<vk::Semaphore>,
    next: usize,
    waits: Vec<vk::Semaphore>,
    next_wait: usize,
}

impl Device {
    pub fn open(backend: Backend, node: &Path) -> Result<Self, String> {
        let (adapter, (device, queue, tier)) = Self::on_node(backend, node)?;
        let vello = match backend {
            Backend::Vulkan => Self::vello_fits(&device, &adapter),
            Backend::Gles => crate::vello::Vello::probe(&device, &queue, &adapter.get_downlevel_capabilities()),
        };
        Ok(Self::assemble(&adapter, (device, queue, tier), backend, vello))
    }

    pub fn probe(backend: Backend, node: &Path) -> Result<String, String> {
        let (adapter, opened) = Self::on_node(backend, node)?;
        Ok(Self::assemble(&adapter, opened, backend, Err("not tried by the probe".into())).describe())
    }

    pub fn open_hardware() -> Result<Self, String> {
        let mut errors = Vec::new();
        let mut adapters: Vec<_> = Self::adapters(Backend::Vulkan).into_iter().filter(Self::admitted).collect();
        adapters.sort_by_key(|a| match a.get_info().device_type {
            wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::IntegratedGpu => 0,
            wgpu::DeviceType::Cpu => 2,
            _ => 1,
        });
        let (adapter, opened) = adapters
            .into_iter()
            .find_map(|adapter| match Self::open_adapter(Backend::Vulkan, &adapter) {
                Ok(opened) => Some((adapter, opened)),
                Err(e) => {
                    errors.push(format!("{}: {e}", adapter.get_info().name));
                    None
                }
            })
            .ok_or_else(|| if errors.is_empty() { "no GPU (Vulkan)".to_string() } else { errors.join("; ") })?;
        Self::note_cpu(&adapter);
        let vello = Self::vello_fits(&opened.0, &adapter);
        Ok(Self::assemble(&adapter, opened, Backend::Vulkan, vello))
    }

    fn vello_fits(device: &wgpu::Device, adapter: &wgpu::Adapter) -> Result<(), String> {
        crate::vello::Capacity::of(&device.limits(), &adapter.get_downlevel_capabilities()).check()
    }

    pub fn gpu(&self) -> Arc<Gpu> {
        let gpu = Gpu::new(self.device.clone(), self.queue.clone(), self.info.clone());
        gpu.remember(self.facts());
        gpu
    }

    pub fn of(gpu: &Gpu) -> Result<Self, String> {
        let facts = gpu.facts().ok_or_else(|| format!("{} was not opened as a web layer device", gpu.info.name))?;
        Ok(Self::with(gpu.device.clone(), gpu.queue.clone(), gpu.info.clone(), facts.clone()))
    }

    fn facts(&self) -> Facts {
        Facts { backend: self.backend, tier: self.tier, downlevel: self.downlevel.clone(), vello: self.vello.clone() }
    }

    pub fn fits_vello(&self) -> bool {
        self.vello.is_ok()
    }

    pub fn describe(&self) -> String {
        let (info, limits, flags) = (&self.info, self.device.limits(), self.downlevel.flags);
        let flag = |name: &str, f: wgpu::DownlevelFlags| format!("{name}={}", flags.contains(f));
        let vello = match &self.vello {
            Ok(()) => "vello=runs".to_owned(),
            Err(e) => format!("vello=no ({e})"),
        };
        let workgroup = (limits.max_compute_workgroup_size_x, limits.max_compute_workgroup_size_y, limits.max_compute_workgroup_size_z);
        [
            format!("{} ({:?}, {:?}, driver {} {})", info.name, self.backend, info.device_type, info.driver, info.driver_info),
            format!("device tier {}", self.tier),
            format!("max_storage_buffers_per_shader_stage={}", limits.max_storage_buffers_per_shader_stage),
            format!("max_compute_workgroup_size={}x{}x{}", workgroup.0, workgroup.1, workgroup.2),
            format!("max_compute_invocations_per_workgroup={}", limits.max_compute_invocations_per_workgroup),
            format!("max_compute_workgroup_storage_size={}", limits.max_compute_workgroup_storage_size),
            format!("max_storage_buffer_binding_size={}", limits.max_storage_buffer_binding_size),
            flag("COMPUTE_SHADERS", wgpu::DownlevelFlags::COMPUTE_SHADERS),
            flag("FRAGMENT_WRITABLE_STORAGE", wgpu::DownlevelFlags::FRAGMENT_WRITABLE_STORAGE),
            flag("VERTEX_STORAGE", wgpu::DownlevelFlags::VERTEX_STORAGE),
            flag("INDIRECT_EXECUTION", wgpu::DownlevelFlags::INDIRECT_EXECUTION),
            vello,
        ]
        .into_iter()
        .chain(self.egl_described())
        .collect::<Vec<_>>()
        .join(", ")
    }

    fn egl_described(&self) -> Option<String> {
        (self.backend == Backend::Gles).then(|| match &self.egl {
            Ok(egl) => format!("egl=dma-buf import (storage {}), fences {}", egl.storage(), egl.fences()),
            Err(e) => format!("egl=no ({e})"),
        })
    }

    pub fn draws_pages(&self) -> bool {
        self.fits_vello() && (self.backend == Backend::Vulkan || self.egl.as_ref().is_ok_and(Egl::storage))
    }

    fn assemble(adapter: &wgpu::Adapter, (device, queue, tier): Opened, backend: Backend, vello: Result<(), String>) -> Self {
        super::pipelines::open(&device, &adapter.get_info());
        let facts = Facts { backend, tier, downlevel: adapter.get_downlevel_capabilities(), vello };
        Self::with(device, queue, adapter.get_info(), facts)
    }

    fn with(device: wgpu::Device, queue: wgpu::Queue, info: wgpu::AdapterInfo, Facts { backend, tier, downlevel, vello }: Facts) -> Self {
        let signals = Signals::new(&device, &queue);
        let egl = match backend {
            Backend::Gles => Egl::new(&device),
            Backend::Vulkan => Err("a Vulkan device".into()),
        };
        Self { device, queue, info, backend, tier, downlevel, vello, signals, egl }
    }

    fn adapters(backend: Backend) -> Vec<wgpu::Adapter> {
        let backends = backend.wgpu();
        let base = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        let flags = base.flags | wgpu::InstanceFlags::ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER;
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends, flags, ..base });
        pollster::block_on(instance.enumerate_adapters(backends))
    }

    fn on_node(backend: Backend, node: &Path) -> Result<(wgpu::Adapter, Opened), String> {
        let adapter = Self::pick(Self::adapters(backend), Self::pci_ids(node), backend, node)?;
        Self::note_cpu(&adapter);
        let opened = Self::open_adapter(backend, &adapter).map_err(|e| format!("{}: {e}", adapter.get_info().name))?;
        Ok((adapter, opened))
    }

    fn admitted(adapter: &wgpu::Adapter) -> bool {
        adapter.get_info().device_type != wgpu::DeviceType::Cpu || crate::gpu::allow_cpu()
    }

    fn note_cpu(adapter: &wgpu::Adapter) {
        let info = adapter.get_info();
        if info.device_type == wgpu::DeviceType::Cpu {
            log::warn!(
                "{} ({:?}, driver {}): a CPU device, taken because {}=1 (development and measuring only)",
                info.name,
                info.device_type,
                info.driver,
                crate::gpu::ALLOW_CPU
            );
        }
    }

    fn pci_ids(node: &Path) -> Option<(u32, u32)> {
        let name = node.file_name()?.to_str()?;
        let read = |what: &str| {
            let text = std::fs::read_to_string(format!("/sys/class/drm/{name}/device/{what}")).ok()?;
            u32::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok()
        };
        Some((read("vendor")?, read("device")?))
    }

    fn pick(adapters: Vec<wgpu::Adapter>, ids: Option<(u32, u32)>, backend: Backend, node: &Path) -> Result<wgpu::Adapter, String> {
        let names: Vec<String> = adapters.iter().map(|a| format!("{} ({:?})", a.get_info().name, a.get_info().device_type)).collect();
        let mut hardware: Vec<_> = adapters.into_iter().filter(Self::admitted).collect();
        if let Some((vendor, device)) = ids
            && let Some(at) = hardware.iter().position(|a| (a.get_info().vendor, a.get_info().device) == (vendor, device))
        {
            return Ok(hardware.swap_remove(at));
        }
        let named = std::env::var(crate::gpu::NAMED).ok().filter(|name| !name.is_empty());
        hardware.sort_by_key(|a| {
            let info = a.get_info();
            let cpu = info.device_type == wgpu::DeviceType::Cpu;
            (cpu, !named.as_deref().is_some_and(|name| info.name.contains(name)), info.device_type != wgpu::DeviceType::DiscreteGpu)
        });
        match hardware.len() {
            0 if names.is_empty() => Err(format!("no {backend:?} adapter")),
            0 => Err(format!("only software {backend:?} adapters: {}", names.join(", "))),
            1 => Ok(hardware.remove(0)),
            _ => {
                let chosen = hardware.remove(0);
                log::info!("{} matches none of the {backend:?} adapters (no PCI ids, as in WSL): taking {}", node.display(), chosen.get_info().name);
                Ok(chosen)
            }
        }
    }

    fn open_adapter(backend: Backend, adapter: &wgpu::Adapter) -> Result<Opened, String> {
        if backend == Backend::Vulkan {
            let hal_adapter = unsafe { adapter.as_hal::<Vk>() }.ok_or("not a Vulkan adapter")?;
            let caps = hal_adapter.physical_device_capabilities();
            let missing: Vec<_> = EXTENSIONS.iter().filter(|e| !caps.supports_extension(e)).map(|e| e.to_string_lossy()).collect();
            if !missing.is_empty() {
                return Err(format!("missing Vulkan extensions {}", missing.join(", ")));
            }
        }
        let features = adapter.features() & wgpu::Features::all_webgpu_mask();
        let mut tiers = match backend {
            Backend::Vulkan => DeviceRequest::down_to(features, adapter.limits(), crate::vello::Vello::FLOOR_TIER, crate::vello::Vello::floor()),
            Backend::Gles => DeviceRequest::tiers(features, adapter.limits()),
        };
        for tier in &mut tiers {
            tier.features |= adapter.features() & wgpu::Features::PIPELINE_CACHE;
        }
        let ((device, queue), tier) = DeviceRequest::open("acde", &tiers, |request| match backend {
            Backend::Vulkan => Self::open_tier(adapter, request),
            Backend::Gles => pollster::block_on(adapter.request_device(&request.descriptor("acde"))).map_err(|e| e.to_string()),
        })?;
        Ok((device, queue, tier))
    }

    fn open_tier(adapter: &wgpu::Adapter, request: &DeviceRequest) -> Result<(wgpu::Device, wgpu::Queue), String> {
        let low = Self::low_priority(adapter);
        if let Some(extension) = low {
            match Self::open_vulkan(adapter, request, Some(extension)) {
                Ok(opened) => {
                    Self::note_priority(&format!("low ({})", extension.to_string_lossy()));
                    return Ok(opened);
                }
                Err(e) => log::debug!("a low-priority queue: {e}"),
            }
        }
        let opened = Self::open_vulkan(adapter, request, None)?;
        Self::note_priority(if low.is_some() { "normal (low was refused)" } else { "normal (no global priority extension)" });
        Ok(opened)
    }

    fn low_priority(adapter: &wgpu::Adapter) -> Option<&'static std::ffi::CStr> {
        let hal_adapter = unsafe { adapter.as_hal::<Vk>() }?;
        let caps = hal_adapter.physical_device_capabilities();
        [ash::khr::global_priority::NAME, ash::ext::global_priority::NAME].into_iter().find(|e| caps.supports_extension(e))
    }

    fn note_priority(granted: &str) {
        static NOTED: std::sync::Once = std::sync::Once::new();
        NOTED.call_once(|| log::info!("web GPU queue priority: {granted}"));
    }

    fn open_vulkan(adapter: &wgpu::Adapter, request: &DeviceRequest, priority: Option<&'static std::ffi::CStr>) -> Result<(wgpu::Device, wgpu::Queue), String> {
        let mut low = vk::DeviceQueueGlobalPriorityCreateInfoKHR::default().global_priority(vk::QueueGlobalPriorityKHR::LOW);
        let hal = unsafe {
            let hal_adapter = adapter.as_hal::<Vk>().ok_or("not a Vulkan adapter")?;
            hal_adapter
                .open_with_callback(
                    request.features,
                    &request.limits,
                    &wgpu::MemoryHints::MemoryUsage,
                    Some(Box::new(|args| {
                        args.extensions.extend(EXTENSIONS);
                        if let Some(extension) = priority {
                            args.extensions.push(extension);
                            if let Some(queue) = args.queue_create_infos.first_mut() {
                                *queue = queue.push_next(&mut low);
                            }
                        }
                    })),
                )
                .map_err(|e| format!("opening the Vulkan device: {e}"))?
        };
        unsafe { adapter.create_device_from_hal::<Vk>(hal, &request.descriptor("acde")) }.map_err(|e| format!("wgpu device: {e}"))
    }

    pub fn wait_for(&mut self, sync_file: OwnedFd) -> Result<(), OwnedFd> {
        match &self.egl {
            Ok(egl) => egl.wait(sync_file),
            Err(_) => self.signals.wait_for(sync_file),
        }
    }

    pub fn arm(&mut self) -> Option<Fence> {
        match &self.egl {
            Ok(egl) => egl.fences().then_some(Fence::Gles),
            Err(_) => self.signals.arm(),
        }
    }

    pub fn sync_file(&self, fence: Fence) -> Option<OwnedFd> {
        match fence {
            Fence::Gles => self.egl.as_ref().ok()?.signal(),
            Fence::Vulkan(_) => self.signals.sync_file(fence),
        }
    }

    const CANVAS: wgpu::TextureUsages = wgpu::TextureUsages::STORAGE_BINDING
        .union(wgpu::TextureUsages::TEXTURE_BINDING)
        .union(wgpu::TextureUsages::COPY_DST)
        .union(wgpu::TextureUsages::COPY_SRC)
        .union(wgpu::TextureUsages::RENDER_ATTACHMENT);

    pub fn import(&self, dmabuf: Dmabuf<'_>, size: (u32, u32)) -> Result<wgpu::Texture, String> {
        match (self.backend, &self.egl) {
            (Backend::Vulkan, _) => self.import_vulkan(dmabuf, size),
            (Backend::Gles, Ok(egl)) => egl.import(dmabuf, DRM_FORMAT_ABGR8888, size, Self::CANVAS),
            (Backend::Gles, Err(e)) => Err(format!("no dma-buf import on this OpenGL ES device: {e}")),
        }
    }

    fn import_vulkan(&self, dmabuf: Dmabuf<'_>, (width, height): (u32, u32)) -> Result<wgpu::Texture, String> {
        unsafe {
            let hal_device = self.device.as_hal::<Vk>().ok_or("not a Vulkan device")?;
            let raw = hal_device.raw_device();
            let layouts = [vk::SubresourceLayout { offset: dmabuf.offset.into(), size: 0, row_pitch: dmabuf.stride.into(), array_pitch: 0, depth_pitch: 0 }];
            let mut explicit = vk::ImageDrmFormatModifierExplicitCreateInfoEXT::default().drm_format_modifier(dmabuf.modifier).plane_layouts(&layouts);
            let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
            let info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(vk::Format::R8G8B8A8_UNORM)
                .extent(vk::Extent3D { width, height, depth: 1 })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
                .usage(
                    vk::ImageUsageFlags::STORAGE
                        | vk::ImageUsageFlags::SAMPLED
                        | vk::ImageUsageFlags::TRANSFER_DST
                        | vk::ImageUsageFlags::TRANSFER_SRC
                        | vk::ImageUsageFlags::COLOR_ATTACHMENT,
                )
                .sharing_mode(vk::SharingMode::EXCLUSIVE)
                .initial_layout(vk::ImageLayout::UNDEFINED)
                .push_next(&mut external)
                .push_next(&mut explicit);
            let image = raw.create_image(&info, None).map_err(|e| format!("VkImage: {e}"))?;
            let requirements = raw.get_image_memory_requirements(image);
            let fd_ext = ash::khr::external_memory_fd::Device::new(hal_device.shared_instance().raw_instance(), raw);
            let mut fd_props = vk::MemoryFdPropertiesKHR::default();
            if let Err(e) = fd_ext.get_memory_fd_properties(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT, dmabuf.fd.as_raw_fd(), &mut fd_props) {
                raw.destroy_image(image, None);
                return Err(format!("dma-buf memory properties: {e}"));
            }
            let types = requirements.memory_type_bits & fd_props.memory_type_bits;
            if types == 0 {
                raw.destroy_image(image, None);
                return Err("no memory type can import this dma-buf".into());
            }
            let fd = dmabuf.fd.as_fd().try_clone_to_owned().map_err(|e| e.to_string())?;
            let mut import = vk::ImportMemoryFdInfoKHR::default().handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT).fd(fd.as_raw_fd());
            let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
            let alloc = vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(types.trailing_zeros())
                .push_next(&mut import)
                .push_next(&mut dedicated);
            let memory = match raw.allocate_memory(&alloc, None) {
                Ok(memory) => {
                    let _ = fd.into_raw_fd();
                    memory
                }
                Err(e) => {
                    raw.destroy_image(image, None);
                    return Err(format!("importing the dma-buf's memory: {e}"));
                }
            };
            if let Err(e) = raw.bind_image_memory(image, memory, 0) {
                raw.free_memory(memory, None);
                raw.destroy_image(image, None);
                return Err(format!("binding the memory: {e}"));
            }
            let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
            let hal_desc = wgpu::hal::TextureDescriptor {
                label: Some("acde canvas"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: crate::gpu::hal_uses(Self::CANVAS),
                memory_flags: wgpu::hal::MemoryFlags::empty(),
                view_formats: vec![],
            };
            let hal_texture = hal_device.texture_from_raw(image, &hal_desc, None, wgpu::hal::vulkan::TextureMemory::Dedicated(memory));
            drop(hal_device);
            Ok(self.device.create_texture_from_hal::<Vk>(
                hal_texture,
                &wgpu::TextureDescriptor {
                    label: Some("acde canvas"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: Self::CANVAS,
                    view_formats: &[],
                },
                wgpu::TextureUses::UNINITIALIZED,
            ))
        }
    }
}

pub struct Exported {
    pub fd: OwnedFd,
    pub offset: u32,
    pub stride: u32,
    pub modifier: u64,
}

pub struct Export<'a> {
    pub size: (u32, u32),
    pub format: wgpu::TextureFormat,
    pub modifiers: &'a [u64],
    pub usage: wgpu::TextureUsages,
}

impl Exported {
    pub fn dmabuf(&self) -> Dmabuf<'_> {
        Dmabuf { fd: self.fd.as_fd(), offset: self.offset, stride: self.stride, modifier: self.modifier }
    }

    const IMAGE: wgpu::TextureUsages = wgpu::TextureUsages::STORAGE_BINDING
        .union(wgpu::TextureUsages::TEXTURE_BINDING)
        .union(wgpu::TextureUsages::COPY_DST)
        .union(wgpu::TextureUsages::COPY_SRC);

    pub fn texture(device: &wgpu::Device, size: (u32, u32)) -> Result<(wgpu::Texture, Exported), String> {
        Self::export(device, &Export { size, format: wgpu::TextureFormat::Rgba8Unorm, modifiers: &[Dmabuf::LINEAR], usage: Self::IMAGE })
    }

    fn vk_format(format: wgpu::TextureFormat) -> Result<vk::Format, String> {
        match format {
            wgpu::TextureFormat::Rgba8Unorm => Ok(vk::Format::R8G8B8A8_UNORM),
            wgpu::TextureFormat::Bgra8Unorm => Ok(vk::Format::B8G8R8A8_UNORM),
            other => Err(format!("an exportable image in {other:?} (Rgba8Unorm or Bgra8Unorm)")),
        }
    }

    pub fn export(device: &wgpu::Device, request: &Export<'_>) -> Result<(wgpu::Texture, Exported), String> {
        let Export { size: (width, height), format, modifiers, usage } = *request;
        let vk_format = Self::vk_format(format)?;
        if modifiers.is_empty() {
            return Err("an exportable image needs at least one modifier".into());
        }
        use wgpu::TextureUsages as U;
        const USES: [(U, vk::ImageUsageFlags); 5] = [
            (U::COPY_SRC, vk::ImageUsageFlags::TRANSFER_SRC),
            (U::COPY_DST, vk::ImageUsageFlags::TRANSFER_DST),
            (U::TEXTURE_BINDING, vk::ImageUsageFlags::SAMPLED),
            (U::STORAGE_BINDING, vk::ImageUsageFlags::STORAGE),
            (U::RENDER_ATTACHMENT, vk::ImageUsageFlags::COLOR_ATTACHMENT),
        ];
        if !USES.iter().fold(U::empty(), |all, (u, _)| all | *u).contains(usage) {
            return Err(format!("an exportable image with usage {usage:?}"));
        }
        let vk_usage = USES.iter().filter(|(u, _)| usage.contains(*u)).fold(vk::ImageUsageFlags::empty(), |all, (_, v)| all | *v);
        let hal_usage = crate::gpu::hal_uses(usage);
        unsafe {
            let hal_device = device.as_hal::<Vk>().ok_or("not a Vulkan device")?;
            let raw = hal_device.raw_device();
            let mut list = vk::ImageDrmFormatModifierListCreateInfoEXT::default().drm_format_modifiers(modifiers);
            let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
            let info = vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(vk_format)
                .extent(vk::Extent3D { width, height, depth: 1 })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
                .usage(vk_usage)
                .sharing_mode(vk::SharingMode::EXCLUSIVE)
                .initial_layout(vk::ImageLayout::UNDEFINED)
                .push_next(&mut external)
                .push_next(&mut list);
            let image = raw.create_image(&info, None).map_err(|e| format!("VkImage: {e}"))?;
            let requirements = raw.get_image_memory_requirements(image);
            let types = requirements.memory_type_bits;
            if types == 0 {
                raw.destroy_image(image, None);
                return Err("no memory type for an exportable image".into());
            }
            let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
            let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
            let alloc = vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(types.trailing_zeros())
                .push_next(&mut export)
                .push_next(&mut dedicated);
            let memory = match raw.allocate_memory(&alloc, None) {
                Ok(m) => m,
                Err(e) => {
                    raw.destroy_image(image, None);
                    return Err(format!("exportable memory: {e}"));
                }
            };
            let fail = |what: String| {
                raw.free_memory(memory, None);
                raw.destroy_image(image, None);
                what
            };
            raw.bind_image_memory(image, memory, 0).map_err(|e| fail(format!("binding the memory: {e}")))?;
            let mut chosen = vk::ImageDrmFormatModifierPropertiesEXT::default();
            ash::ext::image_drm_format_modifier::Device::new(hal_device.shared_instance().raw_instance(), raw)
                .get_image_drm_format_modifier_properties(image, &mut chosen)
                .map_err(|e| fail(format!("the image's modifier: {e}")))?;
            let fd_ext = ash::khr::external_memory_fd::Device::new(hal_device.shared_instance().raw_instance(), raw);
            let fd = fd_ext
                .get_memory_fd(&vk::MemoryGetFdInfoKHR::default().memory(memory).handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT))
                .map_err(|e| fail(format!("exporting the memory: {e}")))?;
            let fd = OwnedFd::from_raw_fd(fd);
            let layout = raw.get_image_subresource_layout(
                image,
                vk::ImageSubresource { aspect_mask: vk::ImageAspectFlags::MEMORY_PLANE_0_EXT, mip_level: 0, array_layer: 0 },
            );
            let (offset, stride) = (u32::try_from(layout.offset), u32::try_from(layout.row_pitch));
            let (Ok(offset), Ok(stride)) = (offset, stride) else { return Err(fail("an image layout past 4 GiB".into())) };
            let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
            let hal_desc = wgpu::hal::TextureDescriptor {
                label: Some("acde exported image"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: hal_usage,
                memory_flags: wgpu::hal::MemoryFlags::empty(),
                view_formats: vec![],
            };
            let hal_texture = hal_device.texture_from_raw(image, &hal_desc, None, wgpu::hal::vulkan::TextureMemory::Dedicated(memory));
            drop(hal_device);
            let texture = device.create_texture_from_hal::<Vk>(
                hal_texture,
                &wgpu::TextureDescriptor {
                    label: Some("acde exported image"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                },
                wgpu::TextureUses::UNINITIALIZED,
            );
            Ok((texture, Exported { fd, offset, stride, modifier: chosen.drm_format_modifier }))
        }
    }
}

impl Signals {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let exports = unsafe { device.as_hal::<Vk>() }.is_some_and(|d| d.enabled_device_extensions().contains(&ash::khr::external_semaphore_fd::NAME));
        let (semaphores, waits) = if exports { (Self::create_semaphores(device), Self::create_waits(device)) } else { (Vec::new(), Vec::new()) };
        Self { device: device.clone(), queue: queue.clone(), semaphores, next: 0, waits, next_wait: 0 }
    }

    fn create_semaphores(device: &wgpu::Device) -> Vec<vk::Semaphore> {
        unsafe {
            let Some(hal_device) = device.as_hal::<Vk>() else { return Vec::new() };
            let raw = hal_device.raw_device();
            (0..SEMAPHORES)
                .map_while(|_| {
                    let mut export = vk::ExportSemaphoreCreateInfo::default().handle_types(vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD);
                    raw.create_semaphore(&vk::SemaphoreCreateInfo::default().push_next(&mut export), None).ok()
                })
                .collect()
        }
    }

    fn create_waits(device: &wgpu::Device) -> Vec<vk::Semaphore> {
        unsafe {
            let Some(hal_device) = device.as_hal::<Vk>() else { return Vec::new() };
            let raw = hal_device.raw_device();
            (0..WAITS).map_while(|_| raw.create_semaphore(&vk::SemaphoreCreateInfo::default(), None).ok()).collect()
        }
    }

    pub fn exports(&self) -> bool {
        !self.semaphores.is_empty()
    }

    pub fn imports(&self) -> bool {
        !self.waits.is_empty()
    }

    pub fn wait_for(&mut self, sync_file: OwnedFd) -> Result<(), OwnedFd> {
        let Some(&semaphore) = self.waits.get(self.next_wait) else { return Err(sync_file) };
        let imported = unsafe {
            let Some(hal_device) = self.device.as_hal::<Vk>() else { return Err(sync_file) };
            let ext = ash::khr::external_semaphore_fd::Device::new(hal_device.shared_instance().raw_instance(), hal_device.raw_device());
            let info = vk::ImportSemaphoreFdInfoKHR::default()
                .semaphore(semaphore)
                .flags(vk::SemaphoreImportFlags::TEMPORARY)
                .handle_type(vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD)
                .fd(sync_file.as_raw_fd());
            ext.import_semaphore_fd(&info).is_ok()
        };
        if !imported {
            return Err(sync_file);
        }
        let _ = sync_file.into_raw_fd();
        if let Some(queue) = unsafe { self.queue.as_hal::<Vk>() } {
            queue.add_wait_semaphore(semaphore, None, vk::PipelineStageFlags::ALL_COMMANDS);
        }
        self.next_wait = (self.next_wait + 1) % self.waits.len();
        Ok(())
    }

    pub fn arm(&mut self) -> Option<Fence> {
        let semaphore = *self.semaphores.get(self.next)?;
        let queue = unsafe { self.queue.as_hal::<Vk>() }?;
        queue.add_signal_semaphore(semaphore, None);
        self.next = (self.next + 1) % self.semaphores.len();
        Some(Fence::Vulkan(semaphore))
    }

    pub fn sync_file(&self, fence: Fence) -> Option<OwnedFd> {
        let Fence::Vulkan(semaphore) = fence else { return None };
        let fd = unsafe {
            let hal_device = self.device.as_hal::<Vk>()?;
            let ext = ash::khr::external_semaphore_fd::Device::new(hal_device.shared_instance().raw_instance(), hal_device.raw_device());
            let info = vk::SemaphoreGetFdInfoKHR::default().semaphore(semaphore).handle_type(vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD);
            ext.get_semaphore_fd(&info).ok()?
        };
        (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
    }
}

#[cfg(test)]
impl Device {
    pub(crate) fn exporting() -> Option<Self> {
        Self::open_hardware().inspect_err(|why| eprintln!("skipped: no Vulkan device here that exports dma-bufs ({why})")).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (64, 32);

    #[test]
    fn the_default_export_stays_a_linear_rgba_image() {
        let Some(device) = Device::exporting() else { return };
        let (texture, exported) = Exported::texture(&device.device, SIZE).expect("an exported image");
        assert_eq!(texture.format(), wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!(exported.dmabuf().modifier, Dmabuf::LINEAR);
        assert!(exported.stride >= SIZE.0 * 4, "a row holds the width: stride {}", exported.stride);
    }

    #[test]
    fn a_render_target_exports_in_the_format_and_modifier_asked_for() {
        let Some(device) = Device::exporting() else { return };
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC;
        let request = Export { size: SIZE, format: wgpu::TextureFormat::Bgra8Unorm, modifiers: &[Dmabuf::LINEAR], usage };
        let (texture, exported) = Exported::export(&device.device, &request).expect("an exported render target");
        assert_eq!((texture.format(), texture.usage()), (wgpu::TextureFormat::Bgra8Unorm, usage));
        assert_eq!(exported.modifier, Dmabuf::LINEAR, "the only modifier offered is the one chosen");
        assert!(exported.stride >= SIZE.0 * 4, "a row holds the width: stride {}", exported.stride);
    }

    #[test]
    fn an_export_without_a_modifier_or_in_another_format_is_refused() {
        let Some(device) = Device::exporting() else { return };
        let usage = wgpu::TextureUsages::COPY_SRC;
        let none = Export { size: SIZE, format: wgpu::TextureFormat::Rgba8Unorm, modifiers: &[], usage };
        assert!(Exported::export(&device.device, &none).is_err());
        let float = Export { size: SIZE, format: wgpu::TextureFormat::Rgba16Float, modifiers: &[Dmabuf::LINEAR], usage };
        assert!(Exported::export(&device.device, &float).is_err());
    }
}
