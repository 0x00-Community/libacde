use std::sync::Arc;
use std::time::Duration;

use acde::gpu::kurbo::{Affine, Rect};
use acde::gpu::peniko::{Color, Fill};
use acde::gpu::{Gpu, PaintScene as _, Scene, wgpu};
use acde::vello::{Overrides, Vello};

const W: u32 = 2722;
const H: u32 = 1670;
const BASE: [u8; 4] = [0, 0, 255, 255];

struct Bench {
    gpu: Arc<Gpu>,
    vello: Vello,
    overrides: Overrides,
    target: wgpu::Texture,
}

impl Bench {
    fn new() -> Self {
        let (_, _, gpu) = Gpu::open("acde clips test").expect("a GPU");
        let mut vello = Vello::new(&gpu.device, &gpu.queue).expect("vello");
        assert!(vello.full_pipelines(Duration::from_secs(60)), "the full GPU pipelines build");
        let overrides = Overrides::from(gpu.images.clone());
        let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST;
        let target = acde::gpu::texture(&gpu.device, (W, H), usage, "clips test target");
        Self { gpu, vello, overrides, target }
    }

    fn pixels(&mut self, scene: Scene, at: &[(u32, u32)]) -> Vec<[u8; 4]> {
        let view = self.target.create_view(&wgpu::TextureViewDescriptor::default());
        let [r, g, b, a] = BASE;
        let blank = Scene::new();
        let base = Color::from_rgba8(r, g, b, a);
        self.vello
            .render([(blank, Affine::IDENTITY)], &mut self.overrides, &view, (W, H), Color::from_rgba8(1, 2, 3, 255), Some(self.gpu.shared.as_ref()))
            .expect("clear");
        self.vello.render([(scene, Affine::IDENTITY)], &mut self.overrides, &view, (W, H), base, Some(self.gpu.shared.as_ref())).expect("render");
        let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
        at.iter().map(|&(x, y)| self.gpu.read(&self.target, [x, y, 1, 1]).expect("read back").try_into().expect("one pixel")).collect()
    }
}

fn clipped(clips: impl IntoIterator<Item = Rect>, red: u8) -> Scene {
    let mut scene = Scene::new();
    let mut depth = 0;
    for clip in clips {
        scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &clip);
        depth += 1;
    }
    scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgb8(red, 0, 0), None, &Rect::new(0.0, 0.0, f64::from(W), f64::from(H)));
    for _ in 0..depth {
        scene.pop_layer();
    }
    scene
}

fn inset(by: f64) -> Rect {
    Rect::new(by, by, f64::from(W) - by, f64::from(H) - by)
}

#[test]
fn the_same_clip_nested_deeply_still_draws() {
    let mut bench = Bench::new();
    let view = Rect::new(0.0, 0.0, f64::from(W), f64::from(H));
    let clips = std::iter::repeat_n(view, 8).chain(std::iter::repeat_n(inset(4.5), 40));
    let got = bench.pixels(clipped(clips, 200), &[(W / 2, H / 2), (8, 8), (1, 1)]);
    assert_eq!(got[0], [200, 0, 0, 255], "the fill shows inside the clips (a blank render leaves the cleared colour)");
    assert_eq!(got[1], [200, 0, 0, 255], "also in an edge tile");
    assert_eq!(got[2], BASE, "outside the clips the base colour shows");
}

#[test]
fn distinct_clips_nested_deeper_than_one_pass_holds_still_draw() {
    let mut bench = Bench::new();
    let depth = 40;
    let scene = clipped((0..depth).map(|i| inset(0.5 + f64::from(i))), 200);
    let view = bench.target.create_view(&wgpu::TextureViewDescriptor::default());
    bench
        .vello
        .render([(Scene::new(), Affine::IDENTITY)], &mut bench.overrides, &view, (W, H), Color::from_rgba8(1, 2, 3, 255), Some(bench.gpu.shared.as_ref()))
        .expect("clear");
    let [r, g, b, a] = BASE;
    bench
        .vello
        .render([(scene, Affine::IDENTITY)], &mut bench.overrides, &view, (W, H), Color::from_rgba8(r, g, b, a), Some(bench.gpu.shared.as_ref()))
        .expect("render");
    let _ = bench.gpu.device.poll(wgpu::PollType::wait_indefinitely());
    let pixels = bench.gpu.read(&bench.target, [0, 0, W, H]).expect("read back");
    let at = |x: u32, y: u32| -> [u8; 4] { pixels[((y * W + x) * 4) as usize..][..4].try_into().expect("a pixel") };
    let inner = depth + 1;
    let wrong = (inner..H - inner).flat_map(|y| (inner..W - inner).map(move |x| (x, y))).filter(|&(x, y)| at(x, y) != [200, 0, 0, 255]).count();
    assert_eq!(wrong, 0, "every pixel inside the innermost clip is the fill, also across the parts' seams");
    assert_eq!(at(0, H / 2), BASE, "outside the outermost clip the base colour shows");
    assert_eq!(at(W - 1, 0), BASE);
}

fn blended(clip: Rect, mix: acde::gpu::peniko::Compose) -> Scene {
    let mut scene = Scene::new();
    let whole = Rect::new(0.0, 0.0, f64::from(W), f64::from(H));
    scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgb8(0, 160, 0), None, &whole);
    scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &clip);
    let blend = acde::gpu::peniko::BlendMode::new(acde::gpu::peniko::Mix::Normal, mix);
    scene.push_layer(Fill::NonZero, blend, 1.0, Affine::IDENTITY, &whole, None, None);
    scene.fill(Fill::NonZero, Affine::IDENTITY, Color::from_rgb8(200, 0, 0), None, &Rect::new(100.0, 100.0, 300.0, 300.0));
    scene.pop_layer();
    scene.pop_layer();
    scene
}

#[test]
fn a_blend_inside_a_clip_blends_the_same_whether_the_clip_could_clip_or_not() {
    let mut bench = Bench::new();
    let whole = Rect::new(0.0, 0.0, f64::from(W), f64::from(H));
    for compose in [acde::gpu::peniko::Compose::DestOut, acde::gpu::peniko::Compose::Xor] {
        let around = bench.pixels(blended(whole, compose), &[(200, 200)]);
        let inside = bench.pixels(blended(whole.inset(-0.5), compose), &[(200, 200)]);
        assert_eq!(around, inside, "{compose:?}: a clip around everything and one that clips half a pixel composite alike");
    }
}

#[test]
fn deep_items_in_cells_with_an_image_draw_in_every_part() {
    let mut bench = Bench::new();
    let side = 64;
    let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST;
    let image = acde::gpu::GpuImage::new(acde::gpu::texture(&bench.gpu.device, (side, side), usage, "clips test image"), &bench.gpu.images);
    let texels: Vec<u8> = (0..side * side).flat_map(|i| [(i % side * 4) as u8, (i / side * 4) as u8, 160, 255]).collect();
    bench.gpu.write(&image, &texels, (side, side), [0, 0], [0, 0, side, side]);
    let (left, right) = (Rect::new(0.0, 0.0, f64::from(W / 2), f64::from(H)), Rect::new(f64::from(W / 2), 0.0, f64::from(W), f64::from(H)));
    let at = (f64::from(W) - 400.0, f64::from(H) - 400.0);
    let mut pictured = clipped((0..40).map(|i| inset(0.5 + f64::from(i))), 120);
    let mut with_image = Scene::new();
    for i in 0..40 {
        with_image.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &inset(0.5 + f64::from(i)));
    }
    with_image.draw_image(image.brush().as_ref(), Affine::translate(at) * Affine::scale(3.0));
    for _ in 0..40 {
        with_image.pop_layer();
    }
    pictured.commands.extend(with_image.commands);
    let view = bench.target.create_view(&wgpu::TextureViewDescriptor::default());
    let shared = Some(bench.gpu.shared.as_ref());
    bench.vello.render([(Scene::new(), Affine::IDENTITY)], &mut bench.overrides, &view, (W, H), Color::from_rgba8(1, 2, 3, 255), shared).expect("clear");
    let [r, g, b, a] = BASE;
    let items = [(clipped((0..40).map(|i| inset(0.5 + f64::from(i))), 200), Affine::IDENTITY, Some(left)), (pictured, Affine::IDENTITY, Some(right))];
    bench.vello.render_clipped(items, &mut bench.overrides, &view, (W, H), Color::from_rgba8(r, g, b, a), shared).expect("render");
    let _ = bench.gpu.device.poll(wgpu::PollType::wait_indefinitely());
    let pixel = |x: u32, y: u32| -> [u8; 4] { bench.gpu.read(&bench.target, [x, y, 1, 1]).expect("read back").try_into().expect("one pixel") };
    for y in [60, H / 2, H - 60] {
        assert_eq!(pixel(60, y), [200, 0, 0, 255], "the left cell at y {y}");
        assert_eq!(pixel(W - 60, y), [120, 0, 0, 255], "the right cell at y {y}");
    }
    for (u, v) in [(0, 0), (10, 20), (63, 63)] {
        let (x, y) = ((at.0 + 3.0 * f64::from(u) + 1.0) as u32, (at.1 + 3.0 * f64::from(v) + 1.0) as u32);
        assert_eq!(pixel(x, y), [(u * 4) as u8, (v * 4) as u8, 160, 255], "texel {u},{v} of the image in the last part");
    }
}
