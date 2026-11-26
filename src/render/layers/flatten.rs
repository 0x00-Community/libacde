use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use kurbo::{Affine, Rect, Shape};
use peniko::{BlendMode, Fill};

use crate::gpu::{DropShadow, Filter, FilterEffect, GaussianBlur, GpuImage, LayerCommand, PaintScene, RenderCommand, Scene};

const MAX_AREA: f64 = 4096.0 * 4096.0;
const KEPT: usize = 24;
const KEPT_PIXELS: f64 = 32.0 * 1024.0 * 1024.0;
const MAX_DEPTH: usize = 8;
const MAX_RENDERS: usize = 32;

static WARNED_DEEP: AtomicBool = AtomicBool::new(false);
static WARNED_MANY: AtomicBool = AtomicBool::new(false);

struct Kept {
    commands: Vec<RenderCommand>,
    filter: Filter,
    area: Rect,
    image: Arc<GpuImage>,
}

static KEEP: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

pub(crate) fn has_effects<'a>(mut commands: impl Iterator<Item = &'a RenderCommand>) -> bool {
    commands.any(|c| matches!(c, RenderCommand::PushLayer(l) if l.filter.is_some() || l.backdrop_filter.is_some()))
}

pub(crate) fn closing(commands: &[RenderCommand], push: usize) -> Option<usize> {
    let mut depth = 0usize;
    (push..commands.len()).find(|&j| match commands[j] {
        RenderCommand::PushLayer(_) | RenderCommand::PushClipLayer(_) => {
            depth += 1;
            false
        }
        RenderCommand::PopLayer => {
            depth = depth.saturating_sub(1);
            depth == 0
        }
        _ => false,
    })
}

fn trim<T>(kept: &mut Vec<T>, pixels: impl Fn(&T) -> f64) {
    let mut total: f64 = kept.iter().map(&pixels).sum();
    while kept.len() > KEPT || (kept.len() > 1 && total > KEPT_PIXELS) {
        total -= pixels(&kept.remove(0));
    }
}

pub(crate) struct Flatten {
    device: f64,
    tolerance: f64,
    viewport: Rect,
    renders: Cell<usize>,
}

impl Flatten {
    pub(crate) fn new(device: f64, tolerance: f64, viewport: Rect) -> Self {
        Self { device, tolerance, viewport, renders: Cell::new(0) }
    }

    pub(crate) fn run(&self, commands: &[RenderCommand]) -> Vec<RenderCommand> {
        self.walk(commands, 0)
    }

    fn walk(&self, commands: &[RenderCommand], depth: usize) -> Vec<RenderCommand> {
        let mut out: Vec<RenderCommand> = Vec::with_capacity(commands.len());
        let mut k = 0;
        while k < commands.len() {
            let RenderCommand::PushLayer(l) = &commands[k] else {
                out.push(commands[k].clone());
                k += 1;
                continue;
            };
            if l.filter.is_none() && l.backdrop_filter.is_none() {
                out.push(commands[k].clone());
                k += 1;
                continue;
            }
            if depth >= MAX_DEPTH {
                if !WARNED_DEEP.swap(true, Ordering::Relaxed) {
                    log::warn!("filters nested deeper than {MAX_DEPTH} levels are left out");
                }
                out.push(RenderCommand::PushLayer(LayerCommand { filter: None, backdrop_filter: None, ..l.clone() }));
                k += 1;
                continue;
            }
            if let Some(backdrop) = l.backdrop_filter.as_deref() {
                out.extend(self.backdrop(&out, l, backdrop));
            }
            let filter = l.filter.as_deref().filter(|f| !f.effects().is_empty());
            let plain = RenderCommand::PushLayer(LayerCommand { filter: None, backdrop_filter: None, ..l.clone() });
            match (filter, closing(commands, k)) {
                (Some(filter), Some(end)) => {
                    let mut inner = Vec::with_capacity(end + 1 - k);
                    inner.push(RenderCommand::PushLayer(LayerCommand { filter: None, backdrop_filter: None, blend: BlendMode::default(), ..l.clone() }));
                    inner.extend(self.walk(&commands[k + 1..end], depth + 1));
                    inner.push(RenderCommand::PopLayer);
                    out.extend(self.filtered(inner, l, filter));
                    k = end + 1;
                }
                _ => {
                    out.push(plain);
                    k += 1;
                }
            }
        }
        out
    }

    fn filtered(&self, inner: Vec<RenderCommand>, l: &LayerCommand, filter: &Filter) -> Vec<RenderCommand> {
        let filter = self.scaled(filter);
        let content = (l.transform * l.clip.clone()).bounding_box();
        let e = filter.expansion();
        let grown = Rect::new(content.x0 + e.x0, content.y0 + e.y0, content.x1 + e.x1, content.y1 + e.y1);
        let Some(area) = self.area(grown) else { return Vec::new() };
        let Some(image) = self.image(inner.clone(), &filter, area) else { return inner };
        let mut scene = Scene::new();
        let rect = Rect::new(0.0, 0.0, area.width(), area.height());
        let blended = l.blend != BlendMode::default();
        if blended {
            scene.push_layer(Fill::NonZero, l.blend, 1.0, Affine::translate(area.origin().to_vec2()), &rect, None, None);
        }
        scene.draw_image(image.brush().as_ref(), Affine::translate(area.origin().to_vec2()));
        if blended {
            scene.pop_layer();
        }
        scene.commands
    }

    fn backdrop(&self, below: &[RenderCommand], l: &LayerCommand, filter: &Filter) -> Vec<RenderCommand> {
        let filter = self.scaled(filter);
        let shape = l.transform * l.clip.clone();
        let e = filter.expansion();
        let b = shape.bounding_box();
        let Some(area) = self.area(Rect::new(b.x0 + e.x0, b.y0 + e.y0, b.x1 + e.x1, b.y1 + e.y1)) else { return Vec::new() };
        let mut drawn = below.to_vec();
        let open = drawn.iter().fold(0isize, |depth, c| match c {
            RenderCommand::PushLayer(_) | RenderCommand::PushClipLayer(_) => depth + 1,
            RenderCommand::PopLayer => depth - 1,
            _ => depth,
        });
        drawn.extend((0..open.max(0)).map(|_| RenderCommand::PopLayer));
        let Some(image) = self.image(drawn, &filter, area) else { return Vec::new() };
        let mut scene = Scene::new();
        scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &shape);
        scene.draw_image(image.brush().as_ref(), Affine::translate(area.origin().to_vec2()));
        scene.pop_layer();
        scene.commands
    }

    fn area(&self, wanted: Rect) -> Option<Rect> {
        let area = wanted.intersect(self.viewport).expand();
        (area.width() >= 1.0 && area.height() >= 1.0 && area.area() <= MAX_AREA).then_some(area)
    }

    fn scaled(&self, filter: &Filter) -> Filter {
        let s = self.device as f32;
        filter
            .effects()
            .iter()
            .map(|e| match *e {
                FilterEffect::GaussianBlur(b) => FilterEffect::GaussianBlur(GaussianBlur { std_deviation: b.std_deviation * s }),
                FilterEffect::DropShadow(d) => {
                    FilterEffect::DropShadow(DropShadow { dx: d.dx * s, dy: d.dy * s, std_deviation: d.std_deviation * s, color: d.color })
                }
                FilterEffect::ColorMatrix(m) => FilterEffect::ColorMatrix(m),
            })
            .collect()
    }

    fn image(&self, commands: Vec<RenderCommand>, filter: &Filter, area: Rect) -> Option<Arc<GpuImage>> {
        let mut kept = KEEP.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = kept.iter().position(|k| k.area == area && k.filter == *filter && k.commands == commands) {
            let hit = kept.remove(at);
            let image = hit.image.clone();
            kept.push(hit);
            return Some(image);
        }
        drop(kept);
        if self.renders.get() >= MAX_RENDERS {
            if !WARNED_MANY.swap(true, Ordering::Relaxed) {
                log::warn!("more than {MAX_RENDERS} nested filters change in one frame; the rest are drawn without them");
            }
            return None;
        }
        self.renders.set(self.renders.get() + 1);
        let size = (area.width() as u32, area.height() as u32);
        let scene = Scene { tolerance: self.tolerance, commands: commands.clone() };
        let image = crate::render::gpu::filtered(scene, size, Affine::translate(-area.origin().to_vec2()), filter)?;
        let mut kept = KEEP.lock().unwrap_or_else(|e| e.into_inner());
        kept.push(Kept { commands, filter: filter.clone(), area, image: image.clone() });
        trim(&mut kept, |k| k.area.area());
        Some(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nested(levels: usize) -> Vec<RenderCommand> {
        let mut scene = Scene::new();
        let blur: Arc<Filter> = Arc::new([FilterEffect::GaussianBlur(GaussianBlur { std_deviation: 1.0 })].into_iter().collect());
        let square = Rect::new(0.0, 0.0, 10.0, 10.0);
        for _ in 0..levels {
            scene.push_layer(Fill::NonZero, BlendMode::default(), 1.0, Affine::IDENTITY, &square, Some(blur.clone()), None);
        }
        for _ in 0..levels {
            scene.pop_layer();
        }
        scene.commands
    }

    #[test]
    fn deeply_nested_filters_stop_at_a_fixed_depth() {
        let commands = nested(100_000);
        let flat = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || Flatten::new(1.0, 0.1, Rect::ZERO).walk(&commands, 0).len())
            .expect("a thread")
            .join()
            .expect("no stack overflow");
        assert_eq!(flat, 0, "outside the viewport nothing is drawn");
    }

    #[test]
    fn kept_images_stay_under_the_pixel_budget() {
        let big = Rect::new(0.0, 0.0, 4096.0, 4096.0);
        let mut kept: Vec<Rect> = Vec::new();
        for _ in 0..KEPT {
            kept.push(big);
            trim(&mut kept, Rect::area);
        }
        assert_eq!(kept.len(), (KEPT_PIXELS / big.area()) as usize, "the oldest go first once the pixels are spent");
        let small = Rect::new(0.0, 0.0, 100.0, 100.0);
        let mut kept = vec![small; KEPT];
        kept.push(small);
        trim(&mut kept, Rect::area);
        assert_eq!(kept.len(), KEPT, "small images are bounded by the count");
        let mut kept = vec![Rect::new(0.0, 0.0, 8192.0, 8192.0)];
        trim(&mut kept, Rect::area);
        assert_eq!(kept.len(), 1, "the newest image is kept even when it alone is over the budget");
    }

    #[test]
    fn one_flatten_spends_one_budget_of_renders_across_runs() {
        let flatten = Flatten::new(1.0, 0.1, Rect::new(0.0, 0.0, 100.0, 100.0));
        for i in 0..MAX_RENDERS + 8 {
            let mut scene = Scene::new();
            let blur: Arc<Filter> = Arc::new([FilterEffect::GaussianBlur(GaussianBlur { std_deviation: 1.0 + i as f32 })].into_iter().collect());
            scene.push_layer(Fill::NonZero, BlendMode::default(), 1.0, Affine::IDENTITY, &Rect::new(0.0, 0.0, 10.0, 10.0), Some(blur), None);
            scene.pop_layer();
            flatten.run(&scene.commands);
        }
        assert_eq!(flatten.renders.get(), MAX_RENDERS, "sibling subtrees in one split share the limit");
    }

    #[test]
    fn filters_below_the_depth_limit_keep_their_layers() {
        let commands = nested(MAX_DEPTH + 3);
        let flat = Flatten::new(1.0, 0.1, Rect::ZERO).walk(&commands, MAX_DEPTH);
        assert_eq!(flat.len(), commands.len(), "past the limit each layer is kept, without its filter");
        assert!(flat.iter().all(|c| !matches!(c, RenderCommand::PushLayer(l) if l.filter.is_some())), "no filter is left");
    }
}
