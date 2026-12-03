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
