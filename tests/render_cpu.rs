use std::sync::Once;
use std::sync::atomic::{AtomicUsize, Ordering};

use acde::gpu::kurbo::{Rect, Shape};
use acde::gpu::peniko::{BlendMode, Compose, ImageAlphaType};
use acde::gpu::{Gpu, Paint, RenderCommand, Scene};
use acde::render::{Document, Dom, NONE, Ns, Options};

const W: u32 = 64;
const H: u32 = 48;
const LIMIT: usize = 300;
const DEEP: (u32, u32) = (61, 47);

static DEEP_DRAWS: AtomicUsize = AtomicUsize::new(0);

type Px = [u8; 4];

fn premultiply([r, g, b, a]: Px) -> Px {
    let k = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
    [k(r), k(g), k(b), a]
}

fn straight([r, g, b, a]: Px) -> Px {
    if a == 0 {
        return [0; 4];
    }
    let k = |c: u8| ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8;
    [k(r), k(g), k(b), a]
}

fn over(src: Px, dst: Px) -> Px {
    let keep = 255 - u32::from(src[3]);
    std::array::from_fn(|i| (u32::from(src[i]) + (u32::from(dst[i]) * keep + 127) / 255) as u8)
}

fn take_out(src: Px, dst: Px) -> Px {
    let keep = 255 - u32::from(src[3]);
    std::array::from_fn(|i| ((u32::from(dst[i]) * keep + 127) / 255) as u8)
}

struct Layer {
    pixels: Vec<Px>,
    blend: BlendMode,
    clip: Rect,
}

enum Pushed {
    Clip(Rect),
    Layer(Layer),
}

struct Raster {
    size: (u32, u32),
    base: Vec<Px>,
    pushed: Vec<Pushed>,
    clip: Rect,
}

impl Raster {
    fn area(&self, bounds: Rect) -> impl Iterator<Item = (u32, u32)> + use<> {
        assert_eq!(bounds.round(), bounds, "the test raster draws whole pixels only");
        let inside = bounds.intersect(self.clip);
        let (x0, y0, x1, y1) = (inside.x0 as u32, inside.y0 as u32, inside.x1 as u32, inside.y1 as u32);
        (y0..y1).flat_map(move |y| (x0..x1).map(move |x| (x, y)))
    }

    fn target(&mut self) -> &mut Vec<Px> {
        match self.pushed.iter_mut().rev().find_map(|p| if let Pushed::Layer(l) = p { Some(l) } else { None }) {
            Some(layer) => &mut layer.pixels,
            None => &mut self.base,
        }
    }

    fn fill(&mut self, bounds: Rect, paint: &Paint) {
        let size = self.size;
        let source = |x: u32, y: u32| -> Px {
            match paint {
                Paint::Solid(color) => {
                    let c = color.to_rgba8();
                    premultiply([c.r, c.g, c.b, c.a])
                }
                Paint::Image(brush) => {
                    let image = &brush.image;
                    assert_eq!((image.width, image.height, image.alpha_type), (size.0, size.1, ImageAlphaType::Alpha), "the canvas's own bitmap");
                    let at = ((y * image.width + x) * 4) as usize;
                    let px = &image.data.data()[at..at + 4];
                    premultiply([px[0], px[1], px[2], px[3]])
                }
                Paint::Gradient(_) => panic!("the test raster has no gradients"),
            }
        };
        let points: Vec<_> = self.area(bounds).collect();
        let target = self.target();
        for (x, y) in points {
            let at = (y * size.0 + x) as usize;
            target[at] = over(source(x, y), target[at]);
        }
    }

    fn pop(&mut self) {
        match self.pushed.pop().expect("a pushed layer") {
            Pushed::Clip(outer) => self.clip = outer,
            Pushed::Layer(layer) => {
                let width = self.size.0;
                let points: Vec<_> = self.area(layer.clip).collect();
                let below = self.target();
                for (x, y) in points {
                    let at = (y * width + x) as usize;
                    below[at] = match layer.blend.compose {
                        Compose::SrcOver => over(layer.pixels[at], below[at]),
                        Compose::DestOut => take_out(layer.pixels[at], below[at]),
                        other => panic!("the test raster has no {other:?}"),
                    };
                }
            }
        }
    }

    fn draw(scene: Scene, size: (u32, u32)) -> Option<Vec<u8>> {
        if size == DEEP {
            DEEP_DRAWS.fetch_add(1, Ordering::SeqCst);
        }
        let blank = || vec![[0u8; 4]; (size.0 * size.1) as usize];
        let whole = Rect::new(0.0, 0.0, f64::from(size.0), f64::from(size.1));
        let mut raster = Raster { size, base: blank(), pushed: Vec::new(), clip: whole };
        for command in scene.commands {
            match command {
                RenderCommand::Fill(fill) => {
                    assert!(fill.brush_transform.is_none() || matches!(fill.brush, Paint::Solid(_)));
                    raster.fill(fill.transform.transform_rect_bbox(fill.shape.bounding_box()), &fill.brush);
                }
                RenderCommand::PushLayer(layer) => {
                    assert_eq!(layer.alpha, 1.0);
                    let clip = layer.transform.transform_rect_bbox(layer.clip.bounding_box());
                    raster.pushed.push(Pushed::Layer(Layer { pixels: blank(), blend: layer.blend, clip }));
                }
                RenderCommand::PushClipLayer(clip) => {
                    let bounds = clip.transform.transform_rect_bbox(clip.clip.bounding_box());
                    assert_eq!(bounds.round(), bounds, "the test raster clips to whole pixels only");
                    raster.pushed.push(Pushed::Clip(raster.clip));
                    raster.clip = raster.clip.intersect(bounds);
                }
                RenderCommand::PopLayer => raster.pop(),
                other => panic!("the test raster cannot draw {other:?}"),
            }
        }
        assert!(raster.pushed.is_empty(), "every layer popped");
        Some(raster.base.into_iter().flat_map(straight).collect())
    }
}

fn on_the_cpu() {
    static SET: Once = Once::new();
    SET.call_once(|| {
        let limit = acde::settings::Settings { canvas_max_commands: Some(LIMIT), ..Default::default() };
        assert!(acde::settings::give(limit).is_ok(), "the command limit is set before anything reads the settings");
        assert!(Gpu::publish(None).is_none(), "no GPU device in this process");
        assert!(acde::render::gpu::set_cpu_raster(Box::new(Raster::draw)), "the test raster is the CPU rasteriser");
    });
}

struct Page {
    document: Document,
    dom: Dom,
    canvas: u32,
}

impl Page {
    fn new((width, height): (u32, u32)) -> Self {
        on_the_cpu();
        let document = Document::new(W + 20, H + 20, 1.0, &Options::default()).expect("document");
        let dom = document.dom();
        let element = |tag: &str| {
            let id = dom.create_element(Ns::Html, tag).expect("element");
            dom.pin(id).expect("pinned");
            id
        };
        let body = element("body");
        dom.insert_before(0, body, NONE).expect("body");
        let canvas = element("canvas");
        dom.set_attribute(canvas, "width", &width.to_string()).expect("width");
        dom.set_attribute(canvas, "height", &height.to_string()).expect("height");
        dom.insert_before(body, canvas, NONE).expect("canvas");
        Self { document, dom, canvas }
    }

    fn run(&self, ops: &Ops) {
        self.dom.canvas(self.canvas, &ops.0).expect("canvas commands");
    }

    fn frame(&self) -> Scene {
        self.document.scene()
    }

    fn flattened(&self) -> bool {
        self.frame().commands.iter().any(|c| matches!(c, RenderCommand::Fill(f) if matches!(f.brush, Paint::Image(_))))
    }

    fn pixels(&self, (width, height): (u32, u32)) -> Vec<u8> {
        self.dom.get_image_data(self.canvas, 0.0, 0.0, f64::from(width), f64::from(height)).expect("getImageData")
    }
}

#[derive(Default)]
struct Ops(Vec<u8>);

impl Ops {
    fn f(mut self, args: &[f32]) -> Self {
        args.iter().for_each(|a| self.0.extend(a.to_le_bytes()));
        self
    }

    fn fill_style(mut self, [r, g, b, a]: [u8; 4]) -> Self {
        self.0.extend([4, 0]);
        self.f(&[f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, f32::from(a) / 255.0])
    }

    fn rect(mut self, kind: u8, [x, y, w, h]: [u32; 4]) -> Self {
        self.0.extend([43, kind]);
        self.f(&[x as f32, y as f32, w as f32, h as f32])
    }

    fn save_and_clip(mut self, [x, y, w, h]: [u32; 4]) -> Self {
        self.0.extend([1, 20, 28]);
        self = self.f(&[x as f32, y as f32, w as f32, h as f32]);
        self.0.extend([42, 0]);
        self
    }

    fn fill_rect(self, rect: [u32; 4]) -> Self {
        self.rect(0, rect)
    }

    fn clear_rect(self, rect: [u32; 4]) -> Self {
        self.rect(2, rect)
    }
}

fn trail(i: u32) -> Ops {
    let colors = [[220, 40, 30, 90], [20, 160, 230, 140], [250, 250, 250, 17], [10, 200, 90, 230], [0, 0, 0, 20]];
    let mut ops = Ops::default();
    for k in 0..5 {
        let (x, y) = ((i * 7 + k * 13) % (W - 8), (i * 5 + k * 11) % (H - 8));
        ops = ops.fill_style(colors[k as usize]).fill_rect([x, y, 3 + (i + k) % 9, 2 + (i * k) % 7]);
    }
    ops.fill_style([30, 30, 60, 20]).fill_rect([0, 0, W, H])
}

#[test]
fn a_canvas_never_cleared_keeps_a_bounded_command_list_on_the_cpu() {
    let page = Page::new((W, H));
    let mut most = 0;
    for i in 0..400 {
        page.run(&trail(i));
        most = most.max(page.frame().commands.len());
    }
    assert!(most < 100, "the page drew up to {most} commands for the canvas: its history was not flattened");
    assert!(page.flattened(), "the canvas holds a bitmap");
}

#[test]
fn a_tiny_canvas_with_an_empty_clear_stays_bounded_on_the_cpu() {
    let page = Page::new((1, 1));
    let mut most = 0;
    for i in 0..1000 {
        page.run(&Ops::default().clear_rect([0, 0, 0, 0]).fill_style([200, 10, 10, 200]).fill_rect([i % 3, 0, 1, 1]));
        most = most.max(page.frame().commands.len());
    }
    assert!(most < 400, "a 1x1 canvas drew up to {most} commands");
}

#[test]
fn flattening_on_the_cpu_keeps_every_pixel() {
    let (flattened, kept) = (Page::new((W, H)), Page::new((W, H)));
    let mut flattens = 0;
    for i in 0..40 {
        let ops = if i % 37 == 5 { trail(i).clear_rect([(i % 40) + 2, 3, 9, 7]) } else { trail(i) };
        flattened.run(&ops);
        kept.run(&ops);
        flattens += usize::from(flattened.flattened());
        if i % 10 == 9 {
            assert_eq!(flattened.pixels((W, H)), kept.pixels((W, H)), "frame {i}: the flattened canvas reads back the same pixels");
        }
    }
    assert!(flattens > 20, "the canvas was flattened ({flattens} frames drew a bitmap)");
    assert!(!kept.flattened(), "without frames between its runs the other canvas kept its commands");
    assert_eq!(flattened.pixels((W, H)), kept.pixels((W, H)));
}

#[test]
fn a_canvas_cleared_every_frame_never_flattens_even_when_sent_in_parts() {
    let page = Page::new((W, H));
    for i in 0..60 {
        let mut ops = Ops::default().clear_rect([0, 0, W, H]).fill_style([10, 20, 30, 128]);
        for _ in 0..24 {
            ops = ops.fill_rect([0, 0, W, H]);
        }
        page.run(&ops);
        page.run(&trail(i));
        page.run(&trail(i + 1));
        assert!(!page.flattened(), "frame {i}: a canvas cleared every frame was flattened");
    }
}

#[test]
fn a_clip_stack_deeper_than_the_command_limit_does_not_flatten_on_every_command() {
    let page = Page::new(DEEP);
    let mut nest = Ops::default();
    for k in 0..LIMIT as u32 * 3 + 50 {
        nest = nest.save_and_clip([k % 3, k % 2, DEEP.0 - 3, DEEP.1 - 2]);
    }
    page.run(&nest);
    let nested = DEEP_DRAWS.load(Ordering::SeqCst);
    assert!((1..=3).contains(&nested), "{nested} flattens for {} clips: one per {LIMIT} new commands", LIMIT * 3 + 50);
    for i in 0..300 {
        page.run(&trail(i));
        page.frame();
    }
    let drawn = DEEP_DRAWS.load(Ordering::SeqCst) - nested;
    assert!((10..=75).contains(&drawn), "{drawn} flattens in 300 frames under a clip stack deeper than the limit");
}
