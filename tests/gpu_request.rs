use std::time::Duration;

use acde::gpu::kurbo::{Affine, Rect};
use acde::gpu::peniko::{Color, Fill};
use acde::gpu::wgpu::{self, Features, Limits};
use acde::gpu::{DeviceRequest, Gpu, PaintScene as _, Scene};
use acde::vello::{Capacity, Overrides, Vello};

fn limits() -> Limits {
    Limits { max_texture_dimension_2d: 16384, ..Limits::default() }
}

#[test]
fn tiers_go_from_webgpu_features_to_downlevel_limits() {
    let tiers = DeviceRequest::tiers(Features::FLOAT32_FILTERABLE, limits());
    let names: Vec<_> = tiers.iter().map(|t| t.tier).collect();
    assert_eq!(names, ["WebGPU features", "no optional features", "downlevel limits"]);
    assert_eq!(tiers[0].features, Features::FLOAT32_FILTERABLE);
    assert_eq!(tiers[1].features, Features::empty());
    assert_eq!(tiers[1].limits, limits());
    assert_eq!(tiers[2].limits.max_texture_dimension_2d, 16384, "the fallback keeps the adapter's texture size");
}

#[test]
fn an_adapter_without_optional_features_is_not_asked_twice() {
    let tiers = DeviceRequest::tiers(Features::empty(), limits());
    let names: Vec<_> = tiers.iter().map(|t| t.tier).collect();
    assert_eq!(names, ["WebGPU features", "downlevel limits"]);
}

#[test]
fn a_ladder_can_end_at_a_floor_of_its_own() {
    let tiers = DeviceRequest::down_to(Features::FLOAT32_FILTERABLE, limits(), Vello::FLOOR_TIER, Vello::floor());
    let names: Vec<_> = tiers.iter().map(|t| t.tier).collect();
    assert_eq!(names, ["WebGPU features", "no optional features", "vello's minimum limits"]);
    let lowest = &tiers[2].limits;
    assert_eq!(lowest.max_storage_buffers_per_shader_stage, Capacity::VELLO.storage_buffers_per_stage);
    assert_eq!(lowest.max_texture_dimension_2d, 16384, "the floor keeps the adapter's texture size");
    assert_eq!(lowest.max_bind_groups, Limits::downlevel_defaults().max_bind_groups, "the rest stays at the downlevel defaults");
}

#[test]
fn vello_needs_more_than_the_downlevel_defaults_and_the_floor_gives_it() {
    let compute = wgpu::DownlevelCapabilities::default();
    let downlevel = Capacity::of(&Limits::downlevel_defaults(), &compute).check().unwrap_err();
    assert_eq!(downlevel, "4 storage buffers per shader stage, vello needs 8");
    assert_eq!(Capacity::of(&Vello::floor(), &compute).check(), Ok(()));
    assert_eq!(Capacity::of(&Vello::floor(), &compute), Capacity::VELLO);
    let no_compute = wgpu::DownlevelCapabilities { flags: wgpu::DownlevelFlags::empty(), ..compute.clone() };
    assert_eq!(Capacity::of(&Vello::floor(), &no_compute).check(), Err("no compute shaders".to_owned()));
    let small = Limits { max_compute_workgroup_size_x: 128, ..Vello::floor() };
    assert_eq!(Capacity::of(&small, &compute).check(), Err("workgroups of 128 invocations, vello needs 256".to_owned()));
}

#[test]
fn an_opened_device_says_its_tier() {
    let Ok((_, adapter, gpu)) = Gpu::open("tier test") else { return };
    let tiers = ["WebGPU features", "no optional features", Vello::FLOOR_TIER];
    assert!(gpu.tier().is_some_and(|tier| tiers.contains(&tier)), "{:?}", gpu.tier());
    assert_eq!(gpu.is_cpu(), adapter.get_info().device_type == wgpu::DeviceType::Cpu);
    assert_eq!(Capacity::of(&gpu.device.limits(), &adapter.get_downlevel_capabilities()).check(), Ok(()));
}

#[test]
fn a_device_at_vellos_floor_draws_a_page() {
    let (_, candidates) = acde::gpu::adapters();
    let Some(candidate) = candidates.into_iter().next() else { return };
    let adapter = candidate.adapter;
    let request = DeviceRequest { tier: Vello::FLOOR_TIER, features: Features::empty(), limits: Vello::floor().using_resolution(adapter.limits()) };
    let (device, queue) = pollster::block_on(adapter.request_device(&request.descriptor("floor test"))).expect("a device at vello's floor");
    let gpu = Gpu::new(device, queue, adapter.get_info());
    device_errors(&gpu, || {
        let mut vello = Vello::new(&gpu.device, &gpu.queue).expect("vello");
        assert!(vello.full_pipelines(Duration::from_secs(60)), "the full GPU pipelines build");
        draws_a_page(&gpu, &mut vello);
    });
}

#[test]
fn pipelines_that_do_not_validate_are_never_ready() {
    let (_, candidates) = acde::gpu::adapters();
    let Some(candidate) = candidates.into_iter().next() else { return };
    let adapter = candidate.adapter;
    let request =
        DeviceRequest { tier: "downlevel limits", features: Features::empty(), limits: Limits::downlevel_defaults().using_resolution(adapter.limits()) };
    let (device, queue) = pollster::block_on(adapter.request_device(&request.descriptor("below the floor test"))).expect("a downlevel device");
    let gpu = Gpu::new(device, queue, adapter.get_info());
    device_errors(&gpu, || {
        let mut vello = Vello::new(&gpu.device, &gpu.queue).expect("the CPU stages fit a downlevel device");
        assert!(!vello.full_pipelines(Duration::from_secs(60)), "pipelines that fail validation are reported as ready");
        draws_a_page(&gpu, &mut vello);
    });
}

fn draws_a_page(gpu: &Gpu, vello: &mut Vello) {
    let mut overrides = Overrides::from(gpu.images.clone());
    let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC;
    let target = acde::gpu::texture(&gpu.device, (64, 64), usage, "page test target");
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut scene = Scene::new();
    scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgb8(200, 0, 0), None, &Rect::new(0.0, 0.0, 32.0, 64.0));
    let white = Color::from_rgba8(255, 255, 255, 255);
    vello.render([(scene, Affine::IDENTITY)], &mut overrides, &view, (64, 64), white, Some(gpu.shared.as_ref())).expect("render");
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    assert_eq!(gpu.read(&target, [8, 32, 1, 1]).expect("read back"), [200, 0, 0, 255], "the fill");
    assert_eq!(gpu.read(&target, [48, 32, 1, 1]).expect("read back"), [255, 255, 255, 255], "the base colour");
}

fn device_errors(gpu: &Gpu, f: impl FnOnce()) {
    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    f();
    if let Some(error) = pollster::block_on(scope.pop()) {
        panic!("vello on a small device: {error}");
    }
}

#[test]
fn open_falls_back_in_order_and_reports_the_tier() {
    let tiers = DeviceRequest::tiers(Features::FLOAT32_FILTERABLE, limits());
    let mut asked = Vec::new();
    let opened = DeviceRequest::open("test", &tiers, |request| {
        asked.push(request.tier);
        if request.features.is_empty() { Ok(7) } else { Err("feature not supported".to_owned()) }
    });
    assert_eq!(opened, Ok((7, "no optional features")));
    assert_eq!(asked, ["WebGPU features", "no optional features"]);
}

#[test]
fn open_fails_only_when_every_tier_fails() {
    let tiers = DeviceRequest::tiers(Features::FLOAT32_FILTERABLE, limits());
    let opened: Result<(u8, _), _> = DeviceRequest::open("test", &tiers, |request| Err(format!("no {}", request.tier)));
    let error = opened.unwrap_err();
    assert!(error.contains("WebGPU features: no WebGPU features"), "{error}");
    assert!(error.contains("downlevel limits: no downlevel limits"), "{error}");
}

#[test]
fn presented_frames_leave_the_count_once_the_gpu_is_done_with_them() {
    use std::sync::atomic::Ordering;
    let Ok((_, _, gpu)) = acde::gpu::Gpu::open("frames test") else { return };
    for _ in 0..2 {
        let encoder = gpu.device.create_command_encoder(&Default::default());
        gpu.submit([encoder.finish()]);
        let frame = gpu.frame();
        gpu.queue.on_submitted_work_done(move || frame.store(true, Ordering::Release));
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while acde::gpu::Gpu::frames_in_flight(2) > 0 {
        assert!(std::time::Instant::now() < deadline, "the frames never finished");
        std::thread::yield_now();
    }
    let unfinished = gpu.frame();
    assert_eq!(acde::gpu::Gpu::frames_in_flight(2), 1, "a frame whose work was never registered stays in flight");
    unfinished.store(true, Ordering::Release);
    assert_eq!(acde::gpu::Gpu::frames_in_flight(2), 0);
}

#[test]
fn a_held_poll_finishes_a_mapping_without_anyone_else_polling() {
    let Ok((_, _, gpu)) = acde::gpu::Gpu::open("poll test") else { return };
    mappings_finish(gpu);
}

#[cfg(target_os = "linux")]
#[test]
fn a_held_poll_waits_on_a_sync_file_where_the_device_exports_them() {
    let Ok(device) = acde::gpu::Device::open_hardware() else { return };
    mappings_finish(acde::gpu::Gpu::new(device.device.clone(), device.queue.clone(), device.info.clone()));
}

fn mappings_finish(gpu: std::sync::Arc<acde::gpu::Gpu>) {
    let usage = acde::gpu::wgpu::BufferUsages::MAP_READ | acde::gpu::wgpu::BufferUsages::COPY_DST;
    let buffer = gpu.device.create_buffer(&acde::gpu::wgpu::BufferDescriptor { label: None, size: 256, usage, mapped_at_creation: false });
    for round in 0..3 {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.clear_buffer(&buffer, 0, None);
        gpu.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        gpu.hold_poll();
        let held = gpu.clone();
        buffer.slice(..).map_async(acde::gpu::wgpu::MapMode::Read, move |result| {
            _ = tx.send(result.is_ok());
            held.release_poll();
        });
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)), Ok(true), "round {round}");
        buffer.unmap();
    }
}
