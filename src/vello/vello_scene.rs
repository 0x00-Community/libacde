use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use super::clips::{Clips, SPILL_ROOM, Spill};
use super::{Overrides, Shared};
use crate::gpu::{Filter, Glyph, NormalizedCoord, PaintRef, PaintScene, Scene};
use kurbo::{Affine, Rect, Shape, Stroke, Vec2};
use peniko::{BlendMode, BrushRef, Color, Fill, FontData, StyleRef};

static BUILDS: AtomicU64 = AtomicU64::new(1);

struct VelloScene<'s> {
    scene: &'s mut vello::Scene,
    clips: Clips,
}

struct Full {
    renderer: vello::Renderer,
    spent: Duration,
}

enum Pipelines {
    Building(mpsc::Receiver<Result<Full, String>>),
    Full,
    Failed,
}

struct WarmUp {
    device: wgpu::Device,
    queue: wgpu::Queue,
    lock: Option<Arc<Shared>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capacity {
    pub compute_shaders: bool,
    pub storage_buffers_per_stage: u32,
    pub workgroup_invocations: u32,
}

impl Capacity {
    pub const VELLO: Self = Self { compute_shaders: true, storage_buffers_per_stage: 8, workgroup_invocations: 256 };

    pub fn of(limits: &wgpu::Limits, downlevel: &wgpu::DownlevelCapabilities) -> Self {
        Self {
            compute_shaders: downlevel.flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS),
            storage_buffers_per_stage: limits.max_storage_buffers_per_shader_stage,
            workgroup_invocations: limits.max_compute_invocations_per_workgroup.min(limits.max_compute_workgroup_size_x),
        }
    }

    pub fn check(&self) -> Result<(), String> {
        let need = Self::VELLO;
        if !self.compute_shaders {
            return Err("no compute shaders".into());
        }
        if self.storage_buffers_per_stage < need.storage_buffers_per_stage {
            return Err(format!("{} storage buffers per shader stage, vello needs {}", self.storage_buffers_per_stage, need.storage_buffers_per_stage));
        }
        if self.workgroup_invocations < need.workgroup_invocations {
            return Err(format!("workgroups of {} invocations, vello needs {}", self.workgroup_invocations, need.workgroup_invocations));
        }
        Ok(())
    }
}

pub struct Vello {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: vello::Renderer,
    pipelines: Pipelines,
    scene: vello::Scene,
    build: u64,
    rendered: bool,
    fit: super::fit::Fit,
    parts: Option<wgpu::Texture>,
}

impl Vello {
    pub const FLOOR_TIER: &'static str = "vello's minimum limits";
    #[cfg(target_os = "linux")]
    const BACKGROUND_NICE: i32 = 10;

    pub fn floor() -> wgpu::Limits {
        let need = Capacity::VELLO;
        let base = wgpu::Limits::downlevel_defaults();
        wgpu::Limits {
            max_storage_buffers_per_shader_stage: base.max_storage_buffers_per_shader_stage.max(need.storage_buffers_per_stage),
            max_compute_invocations_per_workgroup: base.max_compute_invocations_per_workgroup.max(need.workgroup_invocations),
            max_compute_workgroup_size_x: base.max_compute_workgroup_size_x.max(need.workgroup_invocations),
            ..base
        }
    }

    pub fn probe(device: &wgpu::Device, _queue: &wgpu::Queue, downlevel: &wgpu::DownlevelCapabilities) -> Result<(), String> {
        Capacity::of(&device.limits(), downlevel).check()?;
        let started = Instant::now();
        let single = NonZeroUsize::new(1);
        Self::checked(device, || Self::renderer(device, false, single).map(drop)).map_err(|e| format!("vello's pipelines do not build: {e}"))?;
        log::info!("acde: vello's pipelines built in {:.1}ms", started.elapsed().as_secs_f64() * 1000.0);
        Ok(())
    }

    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<Self, String> {
        let renderer = Self::renderer(device, true, None)?;
        Ok(Self::with(device, queue, renderer, Self::build_full(device, None)))
    }

    pub fn warmed(device: &wgpu::Device, queue: &wgpu::Queue, lock: Option<Arc<Shared>>) -> Result<Self, String> {
        let mut renderer = Self::renderer(device, true, None)?;
        let warm = WarmUp { device: device.clone(), queue: queue.clone(), lock };
        if let Err(e) = warm.run(&mut renderer) {
            log::warn!("vello warm-up on the CPU stages: {e}");
        }
        Ok(Self::with(device, queue, renderer, Self::build_full(device, Some(warm))))
    }

    fn with(device: &wgpu::Device, queue: &wgpu::Queue, renderer: vello::Renderer, pipelines: Pipelines) -> Self {
        Self {
            device: device.clone(),
            queue: queue.clone(),
            renderer,
            pipelines,
            scene: vello::Scene::new(),
            build: BUILDS.fetch_add(1, Ordering::Relaxed),
            rendered: false,
            fit: Default::default(),
            parts: None,
        }
    }

    fn renderer(device: &wgpu::Device, use_cpu: bool, threads: Option<NonZeroUsize>) -> Result<vello::Renderer, String> {
        let options = vello::RendererOptions {
            use_cpu,
            antialiasing_support: vello::AaSupport::area_only(),
            num_init_threads: threads,
            pipeline_cache: super::pipelines::of(device),
        };
        vello::Renderer::new(device, options).map_err(|e| format!("vello: {e}"))
    }

    fn checked<T>(device: &wgpu::Device, build: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(build)).unwrap_or_else(|_| Err("building vello's pipelines panicked".into()));
        let internal = pollster::block_on(internal.pop());
        let validation = pollster::block_on(validation.pop());
        let errors: Vec<String> = [internal, validation].into_iter().flatten().map(|e| e.to_string()).collect();
        match built {
            Ok(value) if errors.is_empty() => Ok(value),
            Ok(_) => Err(errors.join("; ")),
            Err(e) => Err([e].into_iter().chain(errors).collect::<Vec<_>>().join("; ")),
        }
    }

    fn build_full(device: &wgpu::Device, warm: Option<WarmUp>) -> Pipelines {
        let (ready, building) = mpsc::channel();
        let device = device.clone();
        let spawned = std::thread::Builder::new().name("acde-vello-full".into()).spawn(move || {
            Self::lower_priority();
            let started = Instant::now();
            let full = Self::checked(&device, || {
                let mut renderer = Self::renderer(&device, false, None)?;
                warm.as_ref().map_or(Ok(()), |warm| warm.run(&mut renderer))?;
                Ok(renderer)
            });
            super::pipelines::save(&device);
            _ = ready.send(full.map(|renderer| Full { renderer, spent: started.elapsed() }));
        });
        if let Err(e) = spawned {
            log::warn!("vello: no thread for the full GPU pipelines: {e}");
        }
        Pipelines::Building(building)
    }

    fn lower_priority() {
        #[cfg(target_os = "linux")]
        if let Err(e) = rustix::process::setpriority_process(None, Self::BACKGROUND_NICE) {
            log::debug!("vello: the full pipelines build at the normal priority: {e}");
        }
    }

    pub fn full_pipelines(&mut self, wait: Duration) -> bool {
        self.take_full(wait);
        matches!(self.pipelines, Pipelines::Full)
    }

    fn take_full(&mut self, wait: Duration) {
        let Pipelines::Building(building) = &self.pipelines else { return };
        let ready = match building.recv_timeout(wait) {
            Err(mpsc::RecvTimeoutError::Timeout) => return,
            Err(mpsc::RecvTimeoutError::Disconnected) => Err("the build thread is gone".to_string()),
            Ok(ready) => ready,
        };
        match ready {
            Ok(full) => {
                self.renderer = full.renderer;
                self.build = BUILDS.fetch_add(1, Ordering::Relaxed);
                self.pipelines = Pipelines::Full;
                log::info!("vello: full GPU pipelines ready after {:.1}ms", full.spent.as_secs_f64() * 1000.0);
            }
            Err(e) => {
                self.pipelines = Pipelines::Failed;
                log::warn!("vello: the full GPU pipelines did not build, staying on the CPU stages: {e}");
            }
        }
    }

    pub fn trim(&mut self) -> Result<bool, String> {
        if !self.rendered {
            return Ok(false);
        }
        let started = Instant::now();
        self.take_full(Duration::ZERO);
        let renderer = Self::renderer(&self.device, !matches!(self.pipelines, Pipelines::Full), None)?;
        let pipelines = std::mem::replace(&mut self.pipelines, Pipelines::Failed);
        *self = Self::with(&self.device, &self.queue, renderer, pipelines);
        let _ = self.device.poll(wgpu::PollType::Poll);
        log::debug!(target: "perf::raster", "vello trim ms={:.3}", started.elapsed().as_secs_f64() * 1000.0);
        Ok(true)
    }

    pub fn render(
        &mut self,
        scenes: impl IntoIterator<Item = (Scene, Affine)>,
        overrides: &mut Overrides,
        target: &wgpu::TextureView,
        size: (u32, u32),
        base: Color,
        lock: Option<&Shared>,
    ) -> Result<(), String> {
        self.render_clipped(scenes.into_iter().map(|(scene, place)| (scene, place, None)), overrides, target, size, base, lock)
    }

    pub fn render_clipped(
        &mut self,
        scenes: impl IntoIterator<Item = (Scene, Affine, Option<Rect>)>,
        overrides: &mut Overrides,
        target: &wgpu::TextureView,
        (width, height): (u32, u32),
        base: Color,
        lock: Option<&Shared>,
    ) -> Result<(), String> {
        self.take_full(Duration::ZERO);
        overrides.follow(self.build);
        overrides.forget(&mut self.renderer);
        let bounds = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
        let items: Vec<(Scene, Affine, Option<Rect>)> = scenes.into_iter().collect();
        let parts = Self::parts(&items, (width, height), bounds);
        if parts.len() <= 1 {
            return self.draw(items, overrides, target, (width, height), base, lock);
        }
        let texture = target.texture();
        if !texture.usage().contains(wgpu::TextureUsages::COPY_DST) {
            return Err(format!("vello: a {width}x{height} target too deep in clips for one pass is drawn in parts and needs COPY_DST"));
        }
        log::debug!(target: "perf::raster", "vello: {width}x{height} too deep in clips for one pass, drawn in {} parts", parts.len());
        let scratch = self.part_texture(parts.iter().fold((1, 1), |(w, h), p| (w.max(p[2]), h.max(p[3]))));
        let view = scratch.create_view(&wgpu::TextureViewDescriptor::default());
        for [x, y, w, h] in parts {
            let shift = Affine::translate((-f64::from(x), -f64::from(y)));
            let region = Rect::new(f64::from(x), f64::from(y), f64::from(x + w), f64::from(y + h));
            let seen = |clip: &Option<Rect>| {
                let view = clip.map_or(bounds, |c| c.intersect(bounds)).intersect(region);
                view.width() > 0.0 && view.height() > 0.0
            };
            let part = items
                .iter()
                .filter(|(_, _, clip)| seen(clip))
                .map(|(scene, place, clip)| (scene.clone(), shift * *place, clip.map(|c| shift.transform_rect_bbox(c))));
            self.draw(part, overrides, &view, (w, h), base, lock)?;
            let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("acde vello part") });
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo { texture: &scratch, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
            match lock {
                Some(shared) => _ = shared.submit([encoder.finish()]),
                None => _ = self.queue.submit([encoder.finish()]),
            }
        }
        Ok(())
    }

    fn parts(items: &[(Scene, Affine, Option<Rect>)], size: (u32, u32), bounds: Rect) -> Vec<[u32; 4]> {
        let whole = vec![[0, 0, size.0, size.1]];
        let view = |clip: &Option<Rect>| clip.map_or(bounds, |c| c.intersect(bounds));
        if !items.iter().any(|(scene, place, clip)| Spill::deep(scene, *place, view(clip), clip.is_some())) {
            return whole;
        }
        let mut spill = Spill::new(size);
        for (scene, place, clip) in items {
            spill.add(scene, *place, view(clip), *clip);
        }
        match spill.total() <= SPILL_ROOM {
            true => whole,
            false => spill.parts(size, SPILL_ROOM),
        }
    }

    fn part_texture(&mut self, (width, height): (u32, u32)) -> wgpu::Texture {
        if let Some(texture) = self.parts.as_ref().filter(|t| t.width() >= width && t.height() >= height) {
            return texture.clone();
        }
        let size = self.parts.as_ref().map_or((width, height), |t| (t.width().max(width), t.height().max(height)));
        let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC;
        let texture = super::texture(&self.device, size, usage, "acde vello part");
        self.parts = Some(texture.clone());
        texture
    }

    fn draw(
        &mut self,
        items: impl IntoIterator<Item = (Scene, Affine, Option<Rect>)>,
        overrides: &mut Overrides,
        target: &wgpu::TextureView,
        (width, height): (u32, u32),
        base: Color,
        lock: Option<&Shared>,
    ) -> Result<(), String> {
        self.scene.reset();
        let images = overrides.images().clone();
        let bounds = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
        let mut crops = None;
        for (scene, place, clip) in items {
            let view = clip.map_or(bounds, |c| c.intersect(bounds));
            let scene = self.fit.scene(&self.device, scene, place, view, &images, &mut crops);
            overrides.apply(&mut self.renderer, &scene);
            if let Some(clip) = clip {
                self.scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &clip);
            }
            VelloScene { scene: &mut self.scene, clips: Clips::new(view) }.append_scene(scene, place);
            if clip.is_some() {
                self.scene.pop_layer();
            }
        }
        pad_atlas(&mut self.scene);
        let params = vello::RenderParams { base_color: base, width, height, antialiasing_method: vello::AaConfig::Area };
        self.rendered = true;
        let rendered = {
            let _lock = lock.map(Shared::submit_lock);
            if let Some(crops) = crops {
                self.queue.submit([crops.finish()]);
            }
            self.renderer.render_to_texture(&self.device, &self.queue, &self.scene, target, &params)
        };
        self.fit.done();
        self.scene.reset();
        rendered.map_err(|e| format!("vello: {e}"))?;
        overrides.submitted();
        Ok(())
    }
}

impl WarmUp {
    const SIDE: u32 = 64;
    const POLL: Duration = Duration::from_millis(2);

    fn run(&self, renderer: &mut vello::Renderer) -> Result<(), String> {
        let usage = wgpu::TextureUsages::STORAGE_BINDING;
        let view = super::texture(&self.device, (Self::SIDE, Self::SIDE), usage, "acde warm-up").create_view(&Default::default());
        let mut scene = vello::Scene::new();
        pad_atlas(&mut scene);
        let params = vello::RenderParams { base_color: Color::TRANSPARENT, width: Self::SIDE, height: Self::SIDE, antialiasing_method: vello::AaConfig::Area };
        let rendered = {
            let _lock = self.lock.as_deref().map(Shared::submit_lock);
            renderer.render_to_texture(&self.device, &self.queue, &scene, &view, &params)
        };
        rendered.map_err(|e| format!("vello: {e}"))?;
        self.settle();
        Ok(())
    }

    fn settle(&self) {
        let (done, waiting) = mpsc::channel();
        self.queue.on_submitted_work_done(move || _ = done.send(()));
        while matches!(waiting.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            let _ = self.device.poll(wgpu::PollType::Poll);
            std::thread::sleep(Self::POLL);
        }
    }
}

fn pad_atlas(scene: &mut vello::Scene) {
    let clear = peniko::Gradient::new_linear((0.0, 0.0), (1.0, 0.0)).with_stops([Color::TRANSPARENT, Color::TRANSPARENT]);
    scene.fill(Fill::NonZero, Affine::IDENTITY, &clear, None, &Rect::new(0.0, 0.0, 1.0, 1.0));
}

impl PaintScene for VelloScene<'_> {
    fn reset(&mut self) {
        self.scene.reset();
        self.clips = Clips::new(self.clips.root());
    }

    fn push_layer(
        &mut self,
        fill: Fill,
        blend: impl Into<BlendMode>,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
        _filter: Option<Arc<Filter>>,
        _backdrop_filter: Option<Arc<Filter>>,
    ) {
        if self.clips.push(clip, transform, true) {
            self.scene.push_layer(fill, blend, alpha, transform, clip);
        }
    }

    fn push_clip_layer(&mut self, fill: Fill, transform: Affine, clip: &impl Shape) {
        if self.clips.push(clip, transform, false) {
            self.scene.push_clip_layer(fill, transform, clip);
        }
    }

    fn pop_layer(&mut self) {
        if self.clips.pop() {
            self.scene.pop_layer();
        }
    }

    fn stroke<'a>(&mut self, style: &Stroke, transform: Affine, paint: impl Into<PaintRef<'a>>, paint_transform: Option<Affine>, shape: &impl Shape) {
        self.scene.stroke(style, transform, BrushRef::from(paint.into()), paint_transform, shape);
    }

    fn fill<'a>(&mut self, fill: Fill, transform: Affine, paint: impl Into<PaintRef<'a>>, paint_transform: Option<Affine>, shape: &impl Shape) {
        self.scene.fill(fill, transform, BrushRef::from(paint.into()), paint_transform, shape);
    }

    fn draw_glyphs<'a, 's: 'a>(
        &'s mut self,
        font: &'a FontData,
        font_size: f32,
        hint: bool,
        normalized_coords: &'a [NormalizedCoord],
        embolden: Vec2,
        style: impl Into<StyleRef<'a>>,
        paint: impl Into<PaintRef<'a>>,
        paint_alpha: f32,
        transform: Affine,
        glyph_transform: Option<Affine>,
        glyphs: impl Iterator<Item = Glyph> + Clone,
    ) {
        let outlined = super::fonts::outlined(font);
        let font = outlined.as_ref().unwrap_or(font);
        self.scene
            .draw_glyphs(font)
            .font_size(font_size)
            .hint(hint)
            .normalized_coords(normalized_coords)
            .font_embolden(vello::FontEmbolden::new(kurbo::Diagonal2::new(embolden.x, embolden.y)))
            .brush(BrushRef::from(paint.into()))
            .brush_alpha(paint_alpha)
            .transform(transform)
            .glyph_transform(glyph_transform)
            .draw(style, glyphs.map(|g| vello::Glyph { id: g.id, x: g.x, y: g.y }));
    }

    fn draw_box_shadow(&mut self, transform: Affine, rect: Rect, color: Color, radius: f64, std_dev: f64) {
        self.scene.draw_blurred_rounded_rect(transform, rect, color, radius, std_dev);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use super::{Pipelines, Vello};
    use crate::gpu::{Gpu, GpuImage, PaintScene as _, Scene};
    use crate::vello::Overrides;
    use kurbo::{Affine, Circle, Rect};
    use peniko::{Color, Fill};

    const SIZE: (u32, u32) = (320, 200);
    const SIDE: u32 = 32;
    const CIRCLE: ((f64, f64), f64) = ((90.0, 90.0), 60.0);
    const IMAGE: Rect = Rect::new(180.0, 40.0, 276.0, 136.0);
    const EDGE: f64 = 2.0;

    fn image(gpu: &Gpu) -> Arc<GpuImage> {
        let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST;
        let image = GpuImage::new(crate::gpu::texture(&gpu.device, (SIDE, SIDE), usage, "first frame test image"), &gpu.images);
        let pixels: Vec<u8> = (0..SIDE * SIDE).flat_map(|i| [(i % SIDE * 8) as u8, (i / SIDE * 8) as u8, 160, 255]).collect();
        gpu.write(&image, &pixels, (SIDE, SIDE), [0, 0], [0, 0, SIDE, SIDE]);
        image
    }

    fn scene(image: Option<&Arc<GpuImage>>) -> Scene {
        let mut scene = Scene::new();
        let (center, radius) = CIRCLE;
        scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgb8(232, 238, 248), None, &Rect::new(0.0, 0.0, 320.0, 200.0));
        scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgba8(255, 204, 0, 200), None, &Circle::new(center, radius));
        if let Some(image) = image {
            let scale = IMAGE.width() / f64::from(SIDE);
            scene.draw_image(image.brush().as_ref(), Affine::translate((IMAGE.x0, IMAGE.y0)) * Affine::scale(scale));
        }
        scene
    }

    fn draw(vello: &mut Vello, overrides: &mut Overrides, gpu: &Gpu, scene: Scene) -> Vec<u8> {
        let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC;
        let target = crate::gpu::texture(&gpu.device, SIZE, usage, "first frame test target");
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        vello.render([(scene, Affine::IDENTITY)], overrides, &view, SIZE, Color::TRANSPARENT, Some(gpu.shared.as_ref())).expect("render");
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        gpu.read(&target, [0, 0, SIZE.0, SIZE.1]).expect("read back")
    }

    fn before_and_after_the_swap(image: Option<&Arc<GpuImage>>, gpu: &Gpu) -> (Vec<u8>, Vec<u8>) {
        let mut overrides = Overrides::from(gpu.images.clone());
        let mut vello = Vello::new(&gpu.device, &gpu.queue).expect("vello");
        let Pipelines::Building(building) = std::mem::replace(&mut vello.pipelines, Pipelines::Failed) else {
            panic!("a new vello starts on the CPU stages while the full pipelines build");
        };
        let first = draw(&mut vello, &mut overrides, gpu, scene(image));
        let full = building.recv_timeout(Duration::from_secs(60)).expect("the full pipelines are built");
        let (ready, building) = std::sync::mpsc::channel();
        ready.send(full).expect("hand the full pipelines back");
        vello.pipelines = Pipelines::Building(building);
        let before = vello.build;
        let after = draw(&mut vello, &mut overrides, gpu, scene(image));
        assert!(matches!(vello.pipelines, Pipelines::Full), "the frame after the build swaps to the full pipelines");
        assert_ne!(vello.build, before, "the swap registers the GPU images with the new renderer again");
        (first, after)
    }

    fn near_an_edge(x: f64, y: f64, image: bool) -> bool {
        let ((cx, cy), radius) = CIRCLE;
        let near_circle = ((x - cx).hypot(y - cy) - radius).abs() <= EDGE;
        let inside_image = IMAGE.inflate(EDGE, EDGE).contains((x, y));
        let deep_in_image = IMAGE.inflate(-EDGE, -EDGE).contains((x, y));
        near_circle || (image && inside_image && !deep_in_image)
    }

    #[derive(Debug, Default)]
    struct Differences {
        pixels: usize,
        most: u8,
        on_edges: usize,
        in_image: usize,
        elsewhere: Vec<(u32, u32, [u8; 4], [u8; 4])>,
    }

    fn differences(first: &[u8], after: &[u8], image: bool) -> Differences {
        let mut found = Differences::default();
        let pixels = first.as_chunks::<4>().0.iter().zip(after.as_chunks::<4>().0);
        for (i, (a, b)) in pixels.enumerate().filter(|(_, (a, b))| a != b) {
            let (x, y) = (i as u32 % SIZE.0, i as u32 / SIZE.0);
            let (px, py) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            found.pixels += 1;
            found.most = found.most.max(a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0));
            if near_an_edge(px, py, image) {
                found.on_edges += 1;
            } else if image && IMAGE.contains((px, py)) {
                found.in_image += 1;
            } else if found.elsewhere.len() < 8 {
                found.elsewhere.push((x, y, *a, *b));
            }
        }
        eprintln!("CPU stages vs full pipelines: {found:?}");
        found
    }

    #[test]
    fn the_cpu_stages_and_the_full_pipelines_differ_only_in_edge_coverage() {
        let (_, _, gpu) = Gpu::open("acde first frame test").expect("a GPU");
        let (first, after) = before_and_after_the_swap(None, &gpu);
        let found = differences(&first, &after, false);
        assert!(found.elsewhere.is_empty(), "pixels away from any edge differ: {found:?}");
    }

    #[test]
    fn a_gpu_image_draws_the_same_after_the_swap() {
        let (_, _, gpu) = Gpu::open("acde first frame test").expect("a GPU");
        let image = image(&gpu);
        let (first, after) = before_and_after_the_swap(Some(&image), &gpu);
        let found = differences(&first, &after, true);
        assert_eq!(found.in_image, 0, "the GPU image draws differently after the swap (lost or not registered again): {found:?}");
        assert!(found.elsewhere.is_empty(), "pixels away from any edge differ: {found:?}");
    }
}
