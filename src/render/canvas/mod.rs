use std::sync::Arc;

use crate::gpu::{GpuImage, PaintScene, Scene};
use blitz_dom::BaseDocument;
use kurbo::{Affine, BezPath, Point, Rect, Shape, Stroke, Vec2};
use peniko::{BlendMode, Color, Compose, Fill, ImageQuality, Mix, StyleRef};

use crate::render::error::Result;
use crate::render::gpu;

mod commands;
mod offscreen;
mod path;

pub use offscreen::{CanvasFrame, OffscreenCanvases};

const MAX_COMMANDS: usize = 20_000;
const COMMAND_PX: f64 = 1024.0;
const FLATTEN_PX: f64 = 65_536.0;
const TILE_PX: f64 = 4.0;
pub(crate) const MAX_AREA: u64 = 1 << 28;
const MAX_SIDE: u32 = 32_767;
const MAX_EFFECT_AREA: f64 = 4096.0 * 4096.0;

pub(crate) fn limits() -> (u32, u64) {
    let side = crate::gpu::Gpu::shared().map_or(MAX_SIDE, |gpu| gpu.shared.device.limits().max_texture_dimension_2d.min(MAX_SIDE));
    (side, MAX_AREA)
}

pub(crate) fn fits(width: u32, height: u32) -> bool {
    let (side, area) = limits();
    width > 0 && height > 0 && width <= side && height <= side && u64::from(width) * u64::from(height) <= area
}

pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().ok()?.write_image_data(rgba).ok()?;
    Some(out)
}

fn crop(rgba: &[u8], width: u32, [x, y, w, h]: [u32; 4]) -> Vec<u8> {
    let (stride, row) = (width as usize * 4, w as usize * 4);
    let mut out = Vec::with_capacity(row * h as usize);
    for line in y as usize..(y + h) as usize {
        out.extend_from_slice(&rgba[line * stride + x as usize * 4..][..row]);
    }
    out
}

fn put_area((w, h): (u32, u32), (cw, ch): (i64, i64), at: Point, dirty: Rect) -> Option<([u32; 2], [u32; 4])> {
    let dirty = dirty.abs().intersect(Rect::new(0.0, 0.0, f64::from(w), f64::from(h))).round();
    let (dx, dy) = (at.x.trunc() as i64, at.y.trunc() as i64);
    let (x0, y0) = ((dirty.x0 as i64).max(-dx), (dirty.y0 as i64).max(-dy));
    let (x1, y1) = ((dirty.x1 as i64).min(cw - dx), (dirty.y1 as i64).min(ch - dy));
    (x1 > x0 && y1 > y0).then(|| ([x0 as u32, y0 as u32], [(x0 + dx) as u32, (y0 + dy) as u32, (x1 - x0) as u32, (y1 - y0) as u32]))
}

fn put_rows(canvas: &mut [u8], width: u32, data: &[u8], data_width: u32, [sx, sy]: [u32; 2], [x, y, w, h]: [u32; 4]) {
    let (stride, from_stride, row) = (width as usize * 4, data_width as usize * 4, w as usize * 4);
    for i in 0..h as usize {
        let to = (y as usize + i) * stride + x as usize * 4;
        let from = (sy as usize + i) * from_stride + sx as usize * 4;
        canvas[to..to + row].copy_from_slice(&data[from..from + row]);
    }
}

pub(crate) type TextLayout = blitz_dom::parley::Layout<blitz_dom::node::TextBrush>;

pub(crate) trait Shaper {
    fn shape(&mut self, text: &str, font: &Font, letter: f32, word: f32) -> TextLayout;
}

impl Shaper for BaseDocument {
    fn shape(&mut self, text: &str, font: &Font, letter: f32, word: f32) -> TextLayout {
        self.layout_canvas_text(text, &font.family, font.size, font.weight, font.italic, letter, word)
    }
}

impl Shaper for blitz_dom::CanvasTextShaper {
    fn shape(&mut self, text: &str, font: &Font, letter: f32, word: f32) -> TextLayout {
        let (family, size, weight, italic) = (font.family.as_str(), font.size, font.weight, font.italic);
        self.layout(text, &blitz_dom::CanvasFont { family, size, weight, italic, letter_spacing: letter, word_spacing: word })
    }
}

pub(crate) trait Env: Shaper {
    /// The pixels of a drawn source: kind 0 an `<img>` node, 1 a canvas (or a node that paints a picture). `clean`: the
    /// page checked the source as origin-clean when it recorded the draw (and so did not taint the canvas): an `<img>`
    /// whose image is not origin-clean now (its `src` changed and the new answer arrived since) gives nothing, so
    /// pixels the page never checked cannot reach a canvas it still reads. Canvases and media are tracked by the page.
    fn source(&self, kind: u8, id: u32, clean: bool) -> Option<Source>;

    /// A pattern's pixels: the page snapshots an `<img>` into a canvas for its patterns, so an `<img>` here is only
    /// ever taken when origin-clean
    fn pattern(&self, kind: u8, id: u32) -> Option<peniko::ImageBrush> {
        self.source(kind, id, true)?.raster()
    }
}

pub(crate) enum Source {
    Raster(peniko::ImageBrush),
    Picture(Arc<Scene>, (f64, f64)),
}

impl Source {
    pub(crate) fn raster(self) -> Option<peniko::ImageBrush> {
        let (scene, (w, h)) = match self {
            Source::Raster(brush) => return Some(brush),
            Source::Picture(scene, size) => (scene, size),
        };
        let (w, h) = (w.ceil() as u32, h.ceil() as u32);
        if !fits(w, h) {
            return None;
        }
        if let Some(image) = gpu::draw(Arc::unwrap_or_clone(scene.clone()), (w, h), Affine::IDENTITY) {
            return Some(image.brush());
        }
        let rgba = gpu::cpu_raster(Arc::unwrap_or_clone(scene), (w, h))?;
        Some(peniko::ImageBrush { image: straight_image(Arc::new(rgba), (w, h)), sampler: peniko::ImageSampler::default() })
    }

    fn size(&self) -> (f64, f64) {
        match self {
            Source::Raster(b) => (b.image.width.into(), b.image.height.into()),
            Source::Picture(_, size) => *size,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Font {
    family: String,
    size: f32,
    weight: f32,
    italic: bool,
    spacing: Spacing,
}

impl Default for Font {
    fn default() -> Self {
        Self { family: "sans-serif".into(), size: 10.0, weight: 400.0, italic: false, spacing: Spacing::default() }
    }
}

/// `letterSpacing` / `wordSpacing` of a 2D context: lengths in canvas pixels, or in `em` of the
/// current font when the matching bit of `units` is set (1 = letter, 2 = word).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Spacing {
    letter: f32,
    word: f32,
    letter_em: bool,
    word_em: bool,
}

impl Spacing {
    pub(crate) fn new(letter: f64, word: f64, units: u8) -> Self {
        let clean = |v: f64| if v.is_finite() { v as f32 } else { 0.0 };
        Self { letter: clean(letter), word: clean(word), letter_em: units & 1 != 0, word_em: units & 2 != 0 }
    }

    fn px(self, size: f32) -> (f32, f32) {
        let resolve = |v: f32, em: bool| if em { v * size } else { v };
        (resolve(self.letter, self.letter_em), resolve(self.word, self.word_em))
    }
}

impl Font {
    pub(crate) fn parse(css: &str) -> Option<Self> {
        let mut font = Self::default();
        let mut rest = css.trim();
        loop {
            let (word, tail) = rest.split_once(char::is_whitespace)?;
            match word {
                "normal" | "small-caps" | "condensed" | "expanded" | "semi-condensed" | "semi-expanded" => {}
                "italic" | "oblique" => font.italic = true,
                "bold" | "bolder" => font.weight = 700.0,
                "lighter" => font.weight = 300.0,
                w if w.parse::<f32>().is_ok_and(|n| (1.0..=1000.0).contains(&n)) && !w.contains('.') => font.weight = w.parse().ok()?,
                size => {
                    let size = size.split('/').next()?;
                    let (number, unit) = size.split_at(size.find(|c: char| c.is_ascii_alphabetic() || c == '%')?);
                    let n: f32 = number.parse().ok()?;
                    font.size = match unit {
                        "px" => n,
                        "pt" => n * 4.0 / 3.0,
                        "em" | "rem" => n * 16.0,
                        _ => return None,
                    };
                    font.family = tail.trim().to_owned();
                    return (!font.family.is_empty() && font.size > 0.0).then_some(font);
                }
            }
            rest = tail.trim_start();
        }
    }
}

#[derive(Clone)]
struct State {
    transform: Affine,
    fill: Style,
    stroke_paint: Style,
    shadow: Shadow,
    stroke: Stroke,
    alpha: f32,
    blend: BlendMode,
    font: Font,
    align: u8,
    baseline: u8,
    rtl: bool,
    clips: Vec<(BezPath, Fill)>,
    own: usize,
    filter: Option<Arc<crate::gpu::Filter>>,
    smoothing: ImageQuality,
}

impl Default for State {
    fn default() -> Self {
        Self {
            transform: Affine::IDENTITY,
            fill: Style::solid(Color::BLACK),
            stroke_paint: Style::solid(Color::BLACK),
            shadow: Shadow { color: Color::TRANSPARENT, blur: 0.0, offset: Vec2::ZERO },
            stroke: Stroke::new(1.0),
            alpha: 1.0,
            blend: BlendMode::default(),
            font: Font::default(),
            align: 0,
            baseline: 0,
            rtl: false,
            clips: Vec::new(),
            own: 0,
            filter: None,
            smoothing: ImageQuality::Medium,
        }
    }
}

pub(crate) struct Canvas {
    size: (f64, f64),
    scene: Arc<Scene>,
    closed: usize,
    state: State,
    stack: Vec<State>,
    path: BezPath,
    bitmap: std::cell::OnceCell<Option<Arc<GpuImage>>>,
    cpu: Option<(Arc<Vec<u8>>, peniko::ImageData)>,
    gpu: Option<Arc<GpuImage>>,
    lent: std::cell::Cell<bool>,
    raster: std::cell::OnceCell<Option<peniko::ImageBrush>>,
    work: f64,
    counted: usize,
    carried: f64,
    floor: usize,
}

#[derive(Clone)]
struct Style {
    paint: crate::gpu::Paint,
    pattern: Option<Pattern>,
}

impl Style {
    fn solid(color: Color) -> Self {
        Self { paint: crate::gpu::Paint::from(color), pattern: None }
    }

    fn brush(&self, user: Affine) -> Option<Affine> {
        match (&self.paint, &self.pattern) {
            (_, Some(p)) => Some(user * p.matrix),
            (crate::gpu::Paint::Gradient(_), None) => Some(user),
            _ => None,
        }
    }

    fn clip(&self, user: Affine, size: (f64, f64)) -> Option<BezPath> {
        let p = self.pattern.as_ref()?;
        let (w, h) = p.size;
        let to_canvas = user * p.matrix;
        let far = if to_canvas.determinant().abs() > 1e-12 {
            let (cw, ch) = size;
            let reach = Rect::new(-cw, -ch, 2.0 * cw, 2.0 * ch);
            to_canvas.inverse().transform_rect_bbox(reach).union(Rect::new(0.0, 0.0, w, h)).inflate(1.0, 1.0)
        } else {
            Rect::new(0.0, 0.0, w, h)
        };
        let rect = match p.repeat {
            1 => Rect::new(far.x0, 0.0, far.x1, h),
            2 => Rect::new(0.0, far.y0, w, far.y1),
            3 => Rect::new(0.0, 0.0, w, h),
            _ => return None,
        };
        let mut path = rect.to_path(Scene::TOLERANCE);
        path.apply_affine(to_canvas);
        Some(path)
    }
}

#[derive(Clone)]
struct Pattern {
    size: (f64, f64),
    matrix: Affine,
    repeat: u8,
}

#[derive(Clone, Copy)]
struct Shadow {
    color: Color,
    blur: f64,
    offset: Vec2,
}

impl Shadow {
    fn on(&self) -> bool {
        self.color.components[3] > 0.0 && (self.blur > 0.0 || self.offset != Vec2::ZERO)
    }
}

fn straight_image(rgba: Arc<Vec<u8>>, (width, height): (u32, u32)) -> peniko::ImageData {
    peniko::ImageData { data: peniko::Blob::new(rgba), format: peniko::ImageFormat::Rgba8, alpha_type: peniko::ImageAlphaType::Alpha, width, height }
}

pub(crate) fn image_picture(image: peniko::ImageData, (width, height): (f64, f64)) -> Scene {
    let fit = Affine::scale_non_uniform(width / f64::from(image.width), height / f64::from(image.height));
    let brush = peniko::ImageBrush { image, sampler: peniko::ImageSampler::default() };
    let mut picture = Scene::new();
    picture.fill(Fill::NonZero, Affine::IDENTITY, &crate::gpu::Paint::Image(brush), Some(fit), &Rect::new(0.0, 0.0, width, height));
    picture
}

fn covered(transform: Affine, shape: &BezPath, grow: f64, canvas: Rect) -> f64 {
    let bounds = transform.transform_rect_bbox(shape.bounding_box()).inflate(grow, grow);
    if !bounds.is_finite() {
        return canvas.area();
    }
    bounds.intersect(canvas).area()
}

fn work(command: &crate::gpu::RenderCommand, canvas: Rect) -> f64 {
    use crate::gpu::RenderCommand;
    let pixels = match command {
        RenderCommand::PopLayer => 0.0,
        RenderCommand::Fill(fill) => covered(fill.transform, &fill.shape, 0.0, canvas),
        RenderCommand::Stroke(stroke) => {
            let scale = stroke.transform.determinant().abs().sqrt();
            let reach = stroke.style.width * scale / 2.0 + 1.0;
            let along = stroke.shape.perimeter(1.0) * scale * 2.0 * (reach + TILE_PX);
            covered(stroke.transform, &stroke.shape, reach, canvas).min(if along.is_finite() { along } else { canvas.area() })
        }
        RenderCommand::PushLayer(layer) => covered(layer.transform, &layer.clip, 0.0, canvas),
        RenderCommand::PushClipLayer(clip) => covered(clip.transform, &clip.clip, 0.0, canvas),
        RenderCommand::GlyphRun(run) => {
            let em = f64::from(run.font_size) * run.transform.determinant().abs().sqrt();
            (run.glyphs.len() as f64 * em * em).min(canvas.area())
        }
        RenderCommand::BoxShadow(shadow) => {
            let bounds = shadow.transform.transform_rect_bbox(shadow.rect).inflate(3.0 * shadow.std_dev, 3.0 * shadow.std_dev);
            if bounds.is_finite() { bounds.intersect(canvas).area() } else { canvas.area() }
        }
    };
    COMMAND_PX + if pixels.is_finite() { pixels } else { canvas.area() }
}

impl Canvas {
    pub(crate) fn new(size: (f64, f64)) -> Self {
        Self {
            size,
            scene: Arc::new(Scene::new()),
            closed: 0,
            state: State::default(),
            stack: Vec::new(),
            path: BezPath::new(),
            bitmap: Default::default(),
            cpu: None,
            gpu: None,
            lent: std::cell::Cell::new(false),
            raster: Default::default(),
            work: 0.0,
            counted: 0,
            carried: 0.0,
            floor: 0,
        }
    }

    pub(crate) fn image(image: Arc<GpuImage>) -> Self {
        let size = (image.texture.width().into(), image.texture.height().into());
        let scene = Arc::new(image_picture(image.image(), size));
        let counted = scene.commands.len();
        Self { scene, bitmap: Some(image).into(), counted, floor: counted, ..Self::new(size) }
    }

    pub(crate) fn size(&self) -> (f64, f64) {
        self.size
    }

    fn max_commands() -> Option<usize> {
        static MAX: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
        *MAX.get_or_init(|| match crate::settings::with(|settings| settings.canvas_max_commands) {
            Some(0) => None,
            Some(n) => Some(n),
            None => Some(MAX_COMMANDS),
        })
    }

    fn flatten_at(&self) -> f64 {
        self.size.0 * self.size.1 + FLATTEN_PX
    }

    fn overfull(&self) -> bool {
        Self::max_commands().is_some_and(|max| self.scene.commands.len() > self.floor.saturating_add(max))
    }

    fn settle(&mut self) {
        if Self::max_commands().is_none() {
            return;
        }
        let canvas = Rect::new(0.0, 0.0, self.size.0, self.size.1);
        self.counted = self.counted.min(self.scene.commands.len());
        self.work += self.scene.commands[self.counted..].iter().map(|command| work(command, canvas)).sum::<f64>();
        self.counted = self.scene.commands.len();
        if self.carried > self.flatten_at() || self.overfull() {
            self.flatten();
        }
    }

    pub(crate) fn carry(&mut self) {
        self.carried = self.work;
    }

    fn forget_work(&mut self) {
        self.work = 0.0;
        self.carried = 0.0;
        self.counted = self.scene.commands.len();
        self.floor = self.counted;
    }

    fn scene(&mut self) -> &mut Scene {
        self.bitmap.take();
        self.raster.take();
        self.cpu = None;
        self.gpu = None;
        Arc::make_mut(&mut self.scene)
    }

    pub(crate) fn picture(&self) -> Arc<Scene> {
        let open = self.state.clips.len();
        if self.closed == open {
            return self.scene.clone();
        }
        let mut commands = self.scene.commands[..self.scene.commands.len() - self.closed].to_vec();
        commands.extend((0..open).map(|_| crate::gpu::RenderCommand::PopLayer));
        Arc::new(Scene { tolerance: self.scene.tolerance, commands })
    }

    pub(crate) fn size_of(doc: &BaseDocument, node: blitz_dom::NodeId) -> (f64, f64) {
        let attr = |name: &str, default: f64| {
            doc.get_node(node).and_then(|n| n.attr(blitz_dom::LocalName::from(name))).and_then(|v| v.trim().parse::<u32>().ok()).map_or(default, f64::from)
        };
        (attr("width", 300.0), attr("height", 150.0))
    }

    pub(crate) fn data_url(&self) -> Option<String> {
        let (w, h) = self.pixel_size()?;
        let png = encode_png(w, h, &self.pixels([0, 0, w, h])?)?;
        Some(format!("data:image/png;base64,{}", base64::Engine::encode(&base64::engine::general_purpose::STANDARD, png)))
    }

    fn pixel_size(&self) -> Option<(u32, u32)> {
        let (w, h) = (self.size.0 as u32, self.size.1 as u32);
        fits(w, h).then_some((w, h))
    }

    fn pixels(&self, rect: [u32; 4]) -> Option<Vec<u8>> {
        if let Some(image) = self.bitmap() {
            return gpu::read(&image, rect);
        }
        let size = self.pixel_size()?;
        if let Some((rgba, _)) = &self.cpu {
            return Some(crop(rgba, size.0, rect));
        }
        let [x, y, w, h] = rect;
        if [x, y, w, h] == [0, 0, size.0, size.1] {
            return gpu::cpu_raster(Arc::unwrap_or_clone(self.picture()), size);
        }
        let mut part = Scene::new();
        part.append_scene(Arc::unwrap_or_clone(self.picture()), Affine::translate((-f64::from(x), -f64::from(y))));
        gpu::cpu_raster(part, (w, h))
    }

    fn cpu_pixels(&mut self, (w, h): (u32, u32), to: [u32; 4]) -> Option<Vec<u8>> {
        if let Some((rgba, image)) = self.cpu.take() {
            drop(image);
            self.scene = Arc::new(Scene { tolerance: self.scene.tolerance, commands: Vec::new() });
            return Some(Arc::try_unwrap(rgba).unwrap_or_else(|shared| (*shared).clone()));
        }
        if to == [0, 0, w, h] || self.scene.commands.is_empty() {
            return Some(vec![0; w as usize * h as usize * 4]);
        }
        self.pixels([0, 0, w, h])
    }

    fn render(&self) -> Option<Arc<GpuImage>> {
        let (w, h) = self.pixel_size()?;
        gpu::draw(Arc::unwrap_or_clone(self.picture()), (w, h), Affine::IDENTITY)
    }

    pub(crate) fn bitmap(&self) -> Option<Arc<GpuImage>> {
        if let Some(image) = &self.gpu {
            return Some(image.clone());
        }
        self.bitmap.get_or_init(|| self.render()).clone()
    }

    pub(crate) fn lend(&self) -> Option<Arc<GpuImage>> {
        let image = self.bitmap();
        self.lent.set(image.is_some());
        image
    }

    pub(crate) fn source(&self) -> Source {
        match (self.lend(), &self.cpu) {
            (Some(image), _) => Source::Raster(image.brush()),
            (None, Some((_, image))) => Source::Raster(peniko::ImageBrush { image: image.clone(), sampler: peniko::ImageSampler::default() }),
            (None, None) => Source::Picture(self.picture(), self.size),
        }
    }

    pub(crate) fn pattern(&self) -> Option<peniko::ImageBrush> {
        match self.source() {
            Source::Raster(brush) => Some(brush),
            picture => self.raster.get_or_init(|| picture.raster()).clone(),
        }
    }

    pub(crate) fn run(&mut self, env: &mut dyn Env, ops: &[u8], attached: &[u8]) -> Result<()> {
        if self.pixel_size().is_none() {
            self.drop_commands();
            return Ok(());
        }
        if self.closed > 0 {
            let closed = std::mem::take(&mut self.closed);
            let gpu = self.gpu.take();
            let commands = &mut self.scene().commands;
            commands.truncate(commands.len() - closed);
            self.gpu = gpu;
        }
        let result = self.record(env, ops, attached);
        let open = self.state.clips.len();
        if open > 0 {
            let gpu = self.gpu.take();
            self.scene().commands.extend((0..open).map(|_| crate::gpu::RenderCommand::PopLayer));
            self.gpu = gpu;
        }
        self.closed = open;
        result
    }

    fn save(&mut self) {
        let mut inner = self.state.clone();
        inner.own = 0;
        self.stack.push(std::mem::replace(&mut self.state, inner));
    }

    fn restore(&mut self) {
        let Some(outer) = self.stack.pop() else { return };
        for _ in 0..self.state.own {
            self.scene().pop_layer();
        }
        self.state = outer;
    }

    fn layered(&mut self, bounds: Rect, draw: impl Fn(&mut Scene)) {
        let plain = self.state.alpha >= 1.0 && self.state.blend == BlendMode::default();
        if !plain {
            let bounds = Rect::new(0.0, 0.0, self.size.0, self.size.1);
            let (blend, alpha) = (self.state.blend, self.state.alpha);
            self.scene().push_layer(Fill::NonZero, blend, alpha, Affine::IDENTITY, &bounds, None, None);
        }
        if let Some((tile, place)) = self.shadow_tile(bounds, &draw) {
            self.scene().draw_image(tile.as_ref(), place);
        }
        match self.filtered(bounds, &draw) {
            Some((image, place)) => self.scene().draw_image(image.as_ref(), place),
            None if self.state.filter.is_some() => {}
            None => draw(self.scene()),
        }
        if !plain {
            self.scene().pop_layer();
        }
    }

    fn filtered(&self, bounds: Rect, draw: &dyn Fn(&mut Scene)) -> Option<(peniko::ImageBrush, Affine)> {
        let filter = self.state.filter.as_ref()?;
        let reach = filter.expansion();
        let canvas = Rect::new(0.0, 0.0, self.size.0, self.size.1);
        let grown = Rect::new(bounds.x0 + reach.x0, bounds.y0 + reach.y0, bounds.x1 + reach.x1, bounds.y1 + reach.y1);
        let area = if bounds.is_finite() { grown.intersect(canvas).expand() } else { canvas };
        if area.width() < 1.0 || area.height() < 1.0 || area.width() * area.height() > MAX_EFFECT_AREA {
            return None;
        }
        let mut shape = Scene::new();
        draw(&mut shape);
        let size = (area.width() as u32, area.height() as u32);
        let image = gpu::filtered(shape, size, Affine::translate(-area.origin().to_vec2()), filter)?;
        Some((image.brush(), Affine::translate(area.origin().to_vec2())))
    }

    fn shadow_tile(&self, bounds: Rect, draw: &dyn Fn(&mut Scene)) -> Option<(peniko::ImageBrush, Affine)> {
        let shadow = self.state.shadow;
        if !shadow.on() || !bounds.is_finite() {
            return None;
        }
        let sigma = shadow.blur / 2.0;
        let pad = (3.0 * sigma).ceil();
        let canvas = Rect::new(-pad, -pad, self.size.0 + pad, self.size.1 + pad);
        let area = (bounds + shadow.offset).inflate(pad, pad).intersect(canvas).expand();
        if area.width() < 1.0 || area.height() < 1.0 || area.width() * area.height() > MAX_EFFECT_AREA {
            return None;
        }
        let k = (sigma / 3.0).floor().clamp(1.0, 8.0);
        let (w, h) = ((area.width() / k).ceil() as u32, (area.height() / k).ceil() as u32);
        let mut shape = Scene::new();
        draw(&mut shape);
        let place = Affine::scale(1.0 / k) * Affine::translate(shadow.offset - area.origin().to_vec2());
        let image = gpu::shadow(shape, (w, h), place, sigma / k, shadow.color.components)?;
        let mut tile = image.brush();
        tile.sampler.quality = peniko::ImageQuality::High;
        Some((tile, Affine::translate(area.origin().to_vec2()) * Affine::scale(k)))
    }

    fn sampled(&self, style: &Style) -> Style {
        let mut style = style.clone();
        if let crate::gpu::Paint::Image(brush) = &mut style.paint {
            brush.sampler.quality = self.state.smoothing;
        }
        style
    }

    fn fill(&mut self, path: &BezPath, rule: Fill) {
        let style = self.sampled(&self.state.fill);
        let t = self.state.transform;
        let (brush, clip) = (style.brush(t), style.clip(t, self.size));
        self.layered(path.bounding_box(), |s| Self::clipped(s, clip.as_ref(), |s| s.fill(rule, Affine::IDENTITY, &style.paint, brush, path)));
    }

    fn stroke(&mut self, path: &BezPath) {
        let t = self.state.transform;
        if t.determinant().abs() < 1e-12 {
            return;
        }
        let mut user = path.clone();
        user.apply_affine(t.inverse());
        let (style, stroke) = (self.sampled(&self.state.stroke_paint), self.state.stroke.clone());
        let (brush, clip) = (style.brush(Affine::IDENTITY), style.clip(t, self.size));
        let reach = stroke.width * t.as_coeffs().iter().take(4).map(|c| c.abs()).fold(0.0, f64::max) * stroke.miter_limit.max(1.0);
        self.layered(path.bounding_box().inflate(reach, reach), |s| Self::clipped(s, clip.as_ref(), |s| s.stroke(&stroke, t, &style.paint, brush, &user)));
    }

    fn clipped(s: &mut Scene, clip: Option<&BezPath>, draw: impl FnOnce(&mut Scene)) {
        if let Some(clip) = clip {
            s.push_clip_layer(Fill::NonZero, Affine::IDENTITY, clip);
        }
        draw(s);
        if clip.is_some() {
            s.pop_layer();
        }
    }

    fn put_image_data(&mut self, data: &[u8], (w, h): (u32, u32), at: Point, dirty: Rect) {
        if ![at.x, at.y, dirty.x0, dirty.y0, dirty.x1, dirty.y1].iter().all(|v| v.is_finite()) || data.len() < (w * h * 4) as usize {
            return;
        }
        if self.put_in_place(data, (w, h), at, dirty) {
            return;
        }
        let image = if self.scene.commands.is_empty() { self.pixel_size().and_then(gpu::blank).or_else(|| self.render()) } else { self.render() };
        let Some((cw, ch)) = image.as_ref().map(|image| (image.texture.width(), image.texture.height())).or_else(|| self.pixel_size()) else { return };
        let area = put_area((w, h), (i64::from(cw), i64::from(ch)), at, dirty);
        let Some(image) = image else {
            let Some((from, to)) = area else { return };
            let size = (cw, ch);
            let Some(mut rgba) = self.cpu_pixels(size, to) else { return };
            put_rows(&mut rgba, size.0, data, w, from, to);
            self.restart_cpu(size, Arc::new(rgba));
            return;
        };
        if let Some((from, to)) = area {
            gpu::write(&image, data, (w, h), from, to);
        }
        self.restart(Some(image));
    }

    fn put_in_place(&mut self, data: &[u8], (w, h): (u32, u32), at: Point, dirty: Rect) -> bool {
        let Some(image) = self.gpu.clone() else { return false };
        let (cw, ch) = (i64::from(image.texture.width()), i64::from(image.texture.height()));
        let Some((from, to)) = put_area((w, h), (cw, ch), at, dirty) else { return true };
        let image = if self.lent.get() {
            let Some(copy) = gpu::duplicate(&image) else { return false };
            copy
        } else {
            image
        };
        gpu::write(&image, data, (w, h), from, to);
        image.painted();
        self.restart(Some(image));
        true
    }

    pub(crate) fn read(&self, x: f64, y: f64, width: f64, height: f64) -> Result<Vec<u8>> {
        if ![x, y, width, height].iter().all(|v| v.is_finite()) || (width * height).abs() > MAX_AREA as f64 {
            return Err(crate::render::error::Error::new("IndexSizeError: getImageData: bad rectangle"));
        }
        Ok(self.image_data(Rect::new(x, y, x + width, y + height)))
    }

    fn image_data(&self, area: Rect) -> Vec<u8> {
        let area = area.abs().round();
        let (w, h) = (area.width() as usize, area.height() as usize);
        let mut out = vec![0u8; w * h * 4];
        let Some((cw, ch)) = self.pixel_size() else { return out };
        let (cw, ch) = (i64::from(cw), i64::from(ch));
        let (x0, y0) = (area.x0 as i64, area.y0 as i64);
        let (from_x, to_x) = (x0.clamp(0, cw), (x0 + w as i64).clamp(0, cw));
        let (from_y, to_y) = (y0.clamp(0, ch), (y0 + h as i64).clamp(0, ch));
        if from_x >= to_x || from_y >= to_y {
            return out;
        }
        let Some(data) = self.pixels([from_x as u32, from_y as u32, (to_x - from_x) as u32, (to_y - from_y) as u32]) else { return out };
        let row = ((to_x - from_x) * 4) as usize;
        for (i, line) in data.chunks_exact(row).enumerate() {
            let to = (((from_y - y0) as usize + i) * w + (from_x - x0) as usize) * 4;
            out[to..to + row].copy_from_slice(line);
        }
        out
    }

    fn covers_canvas(&self, rect: &BezPath) -> bool {
        let canvas = Rect::new(0.0, 0.0, self.size.0, self.size.1);
        let t = self.state.transform.as_coeffs();
        self.state.clips.is_empty() && rect.bounding_box().contains_rect(canvas) && rect.elements().len() <= 6 && t[1].abs() < 1e-9 && t[2].abs() < 1e-9
    }

    fn drop_commands(&mut self) {
        self.scene = Arc::new(Scene { tolerance: self.scene.tolerance, commands: Vec::new() });
        self.bitmap.take();
        self.raster.take();
        self.cpu = None;
        self.gpu = None;
        self.forget_work();
    }

    fn opaque_fill(&self) -> bool {
        let solid = matches!(&self.state.fill.paint, crate::gpu::Paint::Solid(c) if c.components[3] >= 1.0) && self.state.fill.pattern.is_none();
        solid
            && self.state.alpha >= 1.0
            && self.state.blend == BlendMode::default()
            && self.state.filter.is_none()
            && self.state.shadow.color.components[3] <= 0.0
    }

    fn clear(&mut self, rect: &BezPath) {
        if self.covers_canvas(rect) {
            self.drop_commands();
            return;
        }
        let scene = self.scene();
        scene.push_layer(Fill::NonZero, BlendMode::new(Mix::Normal, Compose::DestOut), 1.0, Affine::IDENTITY, rect, None, None);
        scene.fill(Fill::NonZero, Affine::IDENTITY, Color::BLACK, None, rect);
        scene.pop_layer();
    }

    fn text(&mut self, shaper: &mut dyn Shaper, text: &str, at: Point, max: f64, stroke: bool) {
        let font = self.state.font.clone();
        let (letter, word) = font.spacing.px(font.size);
        let layout = shaper.shape(text, &font, letter, word);
        let width = f64::from(layout.width());
        let Some(line) = layout.lines().next() else { return };
        let (ascent, descent) = Self::extents(&line);
        let baseline = f64::from(line.metrics().baseline);
        let (left, right) = (0.0, -width);
        let dx = match (self.state.align, self.state.rtl) {
            (0, false) | (2, _) | (1, true) => left,
            (4, _) => -width / 2.0,
            _ => right,
        };
        let dy = match self.state.baseline {
            1 => ascent,
            2 => ascent * 0.8,
            3 => (ascent - descent) / 2.0,
            4 | 5 => -descent,
            _ => 0.0,
        };
        let squeeze = if max.is_finite() && max > 0.0 && width > max { max / width } else { 1.0 };
        let transform =
            self.state.transform * Affine::translate((at.x, at.y)) * Affine::scale_non_uniform(squeeze, 1.0) * Affine::translate((dx, dy - baseline));
        let paint = self.sampled(if stroke { &self.state.stroke_paint } else { &self.state.fill });
        let (brush, clip) = (paint.brush(Affine::IDENTITY), paint.clip(self.state.transform, self.size));
        let paint = paint.paint;
        let style = self.state.stroke.clone();
        let glyph_style = if stroke { StyleRef::Stroke(&style) } else { StyleRef::Fill(Fill::NonZero) };
        let height = f64::from(line.metrics().line_height);
        let bounds = transform.transform_rect_bbox(Rect::new(0.0, 0.0, width, height)).inflate(style.width, style.width);
        self.layered(bounds, |s| {
            Self::clipped(s, clip.as_ref(), |s| {
                for item in line.items() {
                    let blitz_dom::parley::PositionedLayoutItem::GlyphRun(run) = item else { continue };
                    let glyphs = run.positioned_glyphs().map(|g| crate::gpu::Glyph { id: g.id as _, x: g.x, y: g.y });
                    let r = run.run();
                    let coords: &[i16] = bytemuck::cast_slice(r.normalized_coords());
                    s.draw_glyphs(r.font(), r.font_size(), false, coords, Vec2::ZERO, glyph_style, &paint, 1.0, transform, brush, glyphs);
                }
            })
        });
    }

    fn draw_image(&mut self, src: &Source, from: Rect, to: Rect) {
        let (w, h) = src.size();
        let (sx, sy) = (from.x0, from.y0);
        let sw = if from.x1.is_nan() { w } else { from.x1 };
        let sh = if from.y1.is_nan() { h } else { from.y1 };
        let dw = if to.x1.is_nan() { sw } else { to.x1 };
        let dh = if to.y1.is_nan() { sh } else { to.y1 };
        if sw == 0.0 || sh == 0.0 || ![sx, sy, sw, sh, to.x0, to.y0, dw, dh].iter().all(|v| v.is_finite()) {
            return;
        }
        let (t, quality) = (self.state.transform, self.state.smoothing);
        let dst = Rect::new(to.x0, to.y0, to.x0 + dw, to.y0 + dh);
        let place = t * Affine::translate((to.x0, to.y0)) * Affine::scale_non_uniform(dw / sw, dh / sh) * Affine::translate((-sx, -sy));
        let clip = !(matches!(src, Source::Raster(_)) && (sx, sy, sw, sh) == (0.0, 0.0, w, h));
        if let (true, Source::Raster(brush)) = (clip, src) {
            let map = Affine::translate((to.x0, to.y0)) * Affine::scale_non_uniform(dw / sw, dh / sh) * Affine::translate((-sx, -sy));
            let inside = Rect::new(sx, sy, sx + sw, sy + sh).abs().intersect(Rect::new(0.0, 0.0, w, h));
            if inside.width() <= 0.0 || inside.height() <= 0.0 {
                return;
            }
            let shape = map.transform_rect_bbox(inside);
            let paint = crate::gpu::Paint::Image(brush.clone().with_quality(quality));
            self.layered(t.transform_rect_bbox(dst), |s| s.fill(Fill::NonZero, t, &paint, Some(map), &shape));
            return;
        }
        self.layered(t.transform_rect_bbox(dst), |s| {
            if clip {
                s.push_clip_layer(Fill::NonZero, t, &dst);
            }
            match src {
                Source::Raster(brush) => s.draw_image(brush.clone().with_quality(quality).as_ref(), place),
                Source::Picture(picture, _) => s.append_scene((**picture).clone(), place),
            }
            if clip {
                s.pop_layer();
            }
        });
    }

    fn flatten(&mut self) {
        if let Some(image) = self.render() {
            return self.restart(Some(image));
        }
        let drawn = self
            .pixel_size()
            .filter(|_| gpu::cpu_raster_registered())
            .and_then(|size| Some((size, gpu::cpu_raster(Arc::unwrap_or_clone(self.picture()), size)?)));
        let Some((size, rgba)) = drawn else {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| log::warn!("canvas: neither a GPU nor a CPU rasteriser drew the canvas: its commands are kept, not flattened"));
            return self.forget_work();
        };
        self.restart_cpu(size, Arc::new(rgba));
    }

    fn restart(&mut self, image: Option<Arc<GpuImage>>) {
        let mut scene = Scene::new();
        if let Some(image) = &image {
            scene.draw_image(image.brush().as_ref(), Affine::IDENTITY);
        }
        for (path, rule) in &self.state.clips {
            scene.push_clip_layer(*rule, Affine::IDENTITY, path);
        }
        self.scene = Arc::new(scene);
        self.cpu = None;
        self.gpu = image.clone();
        self.lent.set(false);
        self.raster.take();
        self.bitmap = match image {
            Some(image) if self.state.clips.is_empty() => std::cell::OnceCell::from(Some(image)),
            _ => Default::default(),
        };
        self.forget_work();
    }

    fn restart_cpu(&mut self, size: (u32, u32), rgba: Arc<Vec<u8>>) {
        let image = straight_image(rgba.clone(), size);
        let mut scene = Scene::new();
        scene.draw_image(peniko::ImageBrush { image: image.clone(), sampler: peniko::ImageSampler::default() }.as_ref(), Affine::IDENTITY);
        for (path, rule) in &self.state.clips {
            scene.push_clip_layer(*rule, Affine::IDENTITY, path);
        }
        self.scene = Arc::new(scene);
        self.bitmap = Default::default();
        self.raster.take();
        self.gpu = None;
        self.cpu = Some((rgba, image));
        self.forget_work();
    }

    fn extents(line: &blitz_dom::parley::Line<blitz_dom::node::TextBrush>) -> (f64, f64) {
        line.items()
            .filter_map(|item| match item {
                blitz_dom::parley::PositionedLayoutItem::GlyphRun(run) => Some(*run.run().font_metrics()),
                _ => None,
            })
            .fold((0.0, 0.0), |(a, d), m| (f64::max(a, m.ascent.into()), f64::max(d, m.descent.into())))
    }

    fn ink(line: &blitz_dom::parley::Line<blitz_dom::node::TextBrush>) -> Option<Rect> {
        use skrifa::MetadataProvider;
        let baseline = line.metrics().baseline;
        let mut ink: Option<Rect> = None;
        for item in line.items() {
            let blitz_dom::parley::PositionedLayoutItem::GlyphRun(run) = item else { continue };
            let r = run.run();
            let font = r.font();
            let Ok(face) = skrifa::FontRef::from_index(font.data.as_ref(), font.index) else { continue };
            let bits: &[i16] = bytemuck::cast_slice(r.normalized_coords());
            let coords: Vec<_> = bits.iter().map(|c| skrifa::instance::NormalizedCoord::from_bits(*c)).collect();
            let metrics = face.glyph_metrics(skrifa::instance::Size::new(r.font_size()), coords.as_slice());
            for g in run.positioned_glyphs() {
                let Some(b) = metrics.bounds(skrifa::GlyphId::new(g.id)) else { continue };
                if b.x_max <= b.x_min || b.y_max <= b.y_min {
                    continue;
                }
                let y = g.y - baseline;
                let rect = Rect::new(f64::from(g.x + b.x_min), f64::from(y - b.y_max), f64::from(g.x + b.x_max), f64::from(y - b.y_min));
                ink = Some(ink.map_or(rect, |i| i.union(rect)));
            }
        }
        ink
    }

    pub(crate) fn measure(shaper: &mut dyn Shaper, font: &str, text: &str, spacing: Spacing) -> crate::render::TextMetrics {
        let font = Font::parse(font).unwrap_or_default();
        let (letter, word) = spacing.px(font.size);
        let layout = shaper.shape(text, &font, letter, word);
        let width = f64::from(layout.width());
        let line = layout.lines().next();
        let (ascent, descent) = line.as_ref().map_or((0.0, 0.0), Self::extents);
        let ink = line.as_ref().and_then(Self::ink).unwrap_or(Rect::ZERO);
        crate::render::TextMetrics {
            width,
            actual_bounding_box_left: -ink.x0,
            actual_bounding_box_right: ink.x1,
            actual_bounding_box_ascent: -ink.y0,
            actual_bounding_box_descent: ink.y1,
            font_bounding_box_ascent: ascent,
            font_bounding_box_descent: descent,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Canvas, Source, crop, put_area, put_rows};
    use kurbo::{Point, Rect, Shape};
    use std::sync::Arc;

    fn gpu_canvas(side: u32) -> Option<Canvas> {
        if std::env::var_os("ACDE_TEST_GPU").is_none() {
            return None;
        }
        _ = crate::gpu::Gpu::shared()?.set_compositor(Arc::new(crate::vello::VelloCompositor));
        let mut canvas = Canvas::new((f64::from(side), f64::from(side)));
        canvas.put_image_data(&[0; 4], (1, 1), Point::ZERO, Rect::new(0.0, 0.0, 1.0, 1.0));
        canvas.gpu.is_some().then_some(canvas)
    }

    fn tile(side: u32, rgba: [u8; 4]) -> Vec<u8> {
        rgba.repeat((side * side) as usize)
    }

    fn put(canvas: &mut Canvas, data: &[u8], side: u32, x: u32, y: u32) {
        let whole = Rect::new(0.0, 0.0, f64::from(side), f64::from(side));
        canvas.put_image_data(data, (side, side), Point::new(f64::from(x), f64::from(y)), whole);
    }

    #[test]
    fn gpu_puts_in_one_batch_all_land_in_the_same_texture() {
        let Some(mut canvas) = gpu_canvas(4096) else { return eprintln!("no ACDE_TEST_GPU / GPU: skipped") };
        let texture = canvas.gpu.clone().expect("a texture");
        let red = tile(256, [200, 50, 50, 255]);
        let at: Vec<(u32, u32)> = (0..128).map(|i| ((i % 16) * 256, (i / 16) * 512)).collect();
        for &(x, y) in &at {
            put(&mut canvas, &red, 256, x, y);
        }
        assert!(Arc::ptr_eq(&texture, canvas.gpu.as_ref().expect("still plain")), "written in place, no new texture");
        for &(x, y) in &at {
            assert_eq!(canvas.pixels([x + 5, y + 5, 1, 1]).expect("read"), [200, 50, 50, 255], "tile at ({x}, {y})");
        }
        assert_eq!(canvas.pixels([0, 256, 1, 1]).expect("read"), [0, 0, 0, 0], "between the rows: the blank texture is transparent");
    }

    #[test]
    fn gpu_put_into_a_lent_canvas_goes_into_a_copy_and_the_borrower_keeps_its_pixels() {
        let Some(mut canvas) = gpu_canvas(64) else { return eprintln!("no ACDE_TEST_GPU / GPU: skipped") };
        put(&mut canvas, &tile(16, [10, 20, 30, 255]), 16, 0, 0);
        let Source::Raster(lent) = canvas.source() else { panic!("a raster") };
        put(&mut canvas, &tile(16, [90, 80, 70, 128]), 16, 16, 0);
        let now = canvas.gpu.clone().expect("plain");
        assert_ne!(lent.image.data.id(), now.id(), "the put went into a copy");
        assert_eq!(canvas.pixels([1, 1, 1, 1]).expect("read"), [10, 20, 30, 255], "the copy has what was there");
        assert_eq!(canvas.pixels([17, 1, 1, 1]).expect("read"), [90, 80, 70, 128], "straight alpha kept exactly");
        let old = crate::render::gpu::find(lent.image.data.id()).expect("the lent texture lives");
        assert_eq!(crate::render::gpu::read(&old, [17, 1, 1, 1]).expect("read"), [0, 0, 0, 0], "the borrower's pixels did not change");
        put(&mut canvas, &tile(16, [1, 2, 3, 255]), 16, 32, 0);
        assert!(Arc::ptr_eq(&now, canvas.gpu.as_ref().expect("plain")), "not lent any more: in place again");
    }

    #[test]
    fn gpu_puts_between_drawing_still_keep_every_earlier_put() {
        let Some(mut small) = gpu_canvas(2048) else { return eprintln!("no ACDE_TEST_GPU / GPU: skipped") };
        for i in 0..4 {
            small.fill(&Rect::new(0.0, 0.0, 4.0, 4.0).to_path(0.1), peniko::Fill::NonZero);
            put(&mut small, &tile(16, [1, 2, 3, 255]), 16, i * 16, 0);
        }
        let Some(mut canvas) = gpu_canvas(4096) else { return eprintln!("no ACDE_TEST_GPU / GPU: skipped") };
        let red = tile(256, [200, 50, 50, 255]);
        let mut at = Vec::new();
        for i in 0..48u32 {
            let (x, y) = ((i % 16) * 256, (i / 16) * 256);
            put(&mut canvas, &red, 256, x, y);
            canvas.fill(&Rect::new(f64::from(x) + 250.0, f64::from(y) + 250.0, f64::from(x) + 254.0, f64::from(y) + 254.0).to_path(0.1), peniko::Fill::NonZero);
            assert!(canvas.gpu.is_none(), "drawn on: not plain");
            at.push((x, y));
        }
        for &(x, y) in &at {
            assert_eq!(canvas.pixels([x + 5, y + 5, 1, 1]).expect("read"), [200, 50, 50, 255], "tile at ({x}, {y})");
        }
    }

    struct NoEnv;

    impl super::Shaper for NoEnv {
        fn shape(&mut self, _: &str, _: &super::Font, _: f32, _: f32) -> super::TextLayout {
            unreachable!("no text in these tests")
        }
    }

    impl super::Env for NoEnv {
        fn source(&self, _: u8, _: u32, _: bool) -> Option<Source> {
            None
        }
    }

    fn put_op(code: u8, (x, y): (f32, f32), (w, h): (u32, u32), inline: &[u8]) -> Vec<u8> {
        let mut ops = vec![code];
        for v in [x, y, 0.0, 0.0, w as f32, h as f32] {
            ops.extend(v.to_le_bytes());
        }
        ops.extend(w.to_le_bytes());
        ops.extend(h.to_le_bytes());
        ops.extend(inline);
        ops
    }

    #[test]
    fn a_put_with_attached_data_lands_like_an_inline_one() {
        let (blue, red) = ([0, 0, 255, 255].repeat(4), [255, 0, 0, 255].repeat(2));
        let (mut inline, mut attached) = (Canvas::new((4.0, 4.0)), Canvas::new((4.0, 4.0)));
        let mut ops = put_op(46, (0.0, 0.0), (2, 2), &blue);
        ops.extend(put_op(46, (2.0, 2.0), (2, 1), &red));
        inline.run(&mut NoEnv, &ops, &[]).expect("inline puts");
        attached.run(&mut NoEnv, &put_op(48, (0.0, 0.0), (2, 2), &[]), &blue).expect("attached put");
        attached.run(&mut NoEnv, &put_op(48, (2.0, 2.0), (2, 1), &[]), &red).expect("attached put");
        let all = Rect::new(0.0, 0.0, 4.0, 4.0);
        assert_eq!(inline.image_data(all), attached.image_data(all));
        assert_eq!(attached.image_data(Rect::new(3.0, 2.0, 4.0, 3.0)), [255, 0, 0, 255]);
        assert_eq!(attached.image_data(Rect::new(1.0, 1.0, 2.0, 2.0)), [0, 0, 255, 255]);
        assert!(attached.run(&mut NoEnv, &put_op(48, (0.0, 0.0), (2, 2), &[]), &blue[..8]).is_err(), "attached data shorter than the image");
    }

    #[test]
    fn put_area_clips_to_the_canvas_and_the_dirty_rectangle() {
        let all = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert_eq!(put_area((10, 10), (100, 100), Point::new(-4.0, -3.0), all), Some(([4, 3], [0, 0, 6, 7])));
        assert_eq!(put_area((10, 10), (100, 100), Point::new(95.0, 0.0), all), Some(([0, 0], [95, 0, 5, 10])));
        assert_eq!(put_area((10, 10), (100, 100), Point::new(5.0, 5.0), Rect::new(2.0, 3.0, 6.0, 8.0)), Some(([2, 3], [7, 8, 4, 5])));
        assert_eq!(put_area((10, 10), (100, 100), Point::new(100.0, 0.0), all), None);
    }

    #[test]
    fn cpu_puts_keep_the_bitmap_and_reads_and_later_puts_use_it() {
        let mut canvas = Canvas::new((4.0, 3.0));
        let red = [255, 0, 0, 255].repeat(12);
        canvas.put_image_data(&red, (4, 3), Point::ZERO, Rect::new(0.0, 0.0, 4.0, 3.0));
        assert!(canvas.cpu.is_some(), "a put without a GPU image keeps the canvas's pixels");
        let blue = [0, 0, 255, 128].repeat(2);
        canvas.put_image_data(&blue, (2, 1), Point::new(1.0, 2.0), Rect::new(0.0, 0.0, 2.0, 1.0));
        let all = canvas.image_data(Rect::new(0.0, 0.0, 4.0, 3.0));
        let at = |x: usize, y: usize| all[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4].to_vec();
        assert_eq!(at(1, 2), [0, 0, 255, 128]);
        assert_eq!(at(2, 2), [0, 0, 255, 128]);
        assert_eq!(at(0, 2), [255, 0, 0, 255]);
        assert_eq!(at(3, 0), [255, 0, 0, 255]);
        assert_eq!(canvas.image_data(Rect::new(2.0, 2.0, 3.0, 3.0)), [0, 0, 255, 128]);
        assert!(matches!(canvas.source(), Source::Raster(b) if (b.image.width, b.image.height) == (4, 3)), "drawImage takes the bitmap");
        canvas.scene();
        assert!(canvas.cpu.is_none(), "drawing over the bitmap forgets it");
        assert!(matches!(canvas.source(), Source::Picture(..)));
    }

    #[test]
    fn a_cpu_put_that_covers_the_canvas_needs_nothing_drawn_before() {
        use crate::gpu::PaintScene;
        let mut canvas = Canvas::new((2.0, 2.0));
        canvas.scene().fill(peniko::Fill::NonZero, kurbo::Affine::IDENTITY, peniko::Color::BLACK, None, &Rect::new(0.0, 0.0, 1.0, 1.0));
        let green = [0, 255, 0, 255].repeat(4);
        canvas.put_image_data(&green, (2, 2), Point::ZERO, Rect::new(0.0, 0.0, 2.0, 2.0));
        assert_eq!(canvas.image_data(Rect::new(0.0, 0.0, 2.0, 2.0)), green);
    }

    #[test]
    fn put_rows_replaces_only_the_dirty_rectangle_at_its_place() {
        let mut canvas = vec![9u8; 4 * 3 * 4];
        let data: Vec<u8> = (0..2 * 2).flat_map(|i| [i, i, i, 128]).collect();
        put_rows(&mut canvas, 4, &data, 2, [1, 0], [2, 1, 1, 2]);
        let at = |x: usize, y: usize| canvas[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4].to_vec();
        assert_eq!(at(2, 1), [1, 1, 1, 128]);
        assert_eq!(at(2, 2), [3, 3, 3, 128]);
        assert_eq!(at(1, 1), [9, 9, 9, 9]);
        assert_eq!(at(3, 1), [9, 9, 9, 9]);
        assert_eq!(at(2, 0), [9, 9, 9, 9]);
    }

    fn pattern_fill(id: u32, repeat: u8, at: (f32, f32), rect: [f32; 4]) -> Vec<u8> {
        let mut ops = vec![4, 3, 1];
        ops.extend(id.to_le_bytes());
        ops.push(repeat);
        for v in [1.0f32, 0.0, 0.0, 1.0, at.0, at.1] {
            ops.extend(v.to_le_bytes());
        }
        ops.extend([43, 0]);
        for v in rect {
            ops.extend(v.to_le_bytes());
        }
        ops
    }

    struct OneCanvas<'a>(Option<&'a Canvas>);

    impl super::Shaper for OneCanvas<'_> {
        fn shape(&mut self, _: &str, _: &super::Font, _: f32, _: f32) -> super::TextLayout {
            unreachable!("no text in these tests")
        }
    }

    impl super::Env for OneCanvas<'_> {
        fn source(&self, kind: u8, id: u32, _: bool) -> Option<Source> {
            (kind == 1 && id == 7).then(|| self.0.map(Canvas::source)).flatten()
        }

        fn pattern(&self, kind: u8, id: u32) -> Option<peniko::ImageBrush> {
            (kind == 1 && id == 7).then(|| self.0.and_then(Canvas::pattern)).flatten()
        }
    }

    #[test]
    fn a_pattern_of_a_put_canvas_takes_the_kept_bitmap_without_a_raster() {
        let mut tile = Canvas::new((4.0, 4.0));
        let rgba: Vec<u8> = (0..16).flat_map(|i| [i * 10, 0, 0, 255]).collect();
        tile.put_image_data(&rgba, (4, 4), Point::ZERO, Rect::new(0.0, 0.0, 4.0, 4.0));
        let brush = tile.pattern().expect("the kept bitmap");
        assert_eq!((brush.image.width, brush.image.height), (4, 4));
        assert_eq!(brush.image.data.data(), &rgba[..], "the put's pixels, straight");
        assert!(tile.raster.get().is_none(), "nothing rasterized for a bitmap");
    }

    #[test]
    fn a_pattern_whose_source_is_gone_paints_nothing_instead_of_the_previous_style() {
        let mut canvas = Canvas::new((8.0, 8.0));
        let mut red = vec![4, 0];
        for v in [1.0f32, 0.0, 0.0, 1.0] {
            red.extend(v.to_le_bytes());
        }
        canvas.run(&mut OneCanvas(None), &red, &[]).expect("fillStyle red");
        canvas.run(&mut OneCanvas(None), &pattern_fill(7, 0, (0.0, 0.0), [0.0, 0.0, 8.0, 8.0]), &[]).expect("a pattern of nothing");
        assert!(
            matches!(&canvas.state.fill.paint, crate::gpu::Paint::Solid(c) if c.components[3] == 0.0),
            "the fill style is transparent, not the red before it (nor the default black)"
        );
    }

    #[test]
    fn a_band_pattern_clips_to_a_band_that_ends_near_the_canvas() {
        let style = |repeat: u8, matrix: kurbo::Affine| super::Style {
            paint: crate::gpu::Paint::from(peniko::Color::BLACK),
            pattern: Some(super::Pattern { size: (20.0, 20.0), matrix, repeat }),
        };
        let size = (160.0, 120.0);
        let moved = kurbo::Affine::translate((30.0, 25.0));
        let x = style(1, moved).clip(kurbo::Affine::IDENTITY, size).expect("repeat-x clips").bounding_box();
        assert_eq!((x.y0, x.y1), (25.0, 45.0), "repeat-x: one tile high");
        assert!(x.x0 <= -160.0 && x.x1 >= 320.0 && x.x0 > -1000.0 && x.x1 < 1000.0, "repeat-x: the canvas and its reach, not ±1e7: {x:?}");
        let y = style(2, moved).clip(kurbo::Affine::IDENTITY, size).expect("repeat-y clips").bounding_box();
        assert_eq!((y.x0, y.x1), (30.0, 50.0), "repeat-y: one tile wide");
        assert!(y.y0 <= -120.0 && y.y1 >= 240.0 && y.y0 > -1000.0 && y.y1 < 1000.0, "repeat-y: {y:?}");
        let tiny = style(1, kurbo::Affine::scale(0.01)).clip(kurbo::Affine::IDENTITY, size).expect("scaled down").bounding_box();
        assert!(tiny.x0 <= -160.0 && tiny.x1 >= 320.0 && tiny.x1 < 1000.0, "a scaled-down band still spans the canvas: {tiny:?}");
        let turned = style(1, kurbo::Affine::rotate(0.5)).clip(kurbo::Affine::scale(2.0), size).expect("turned").bounding_box();
        assert!(turned.width().max(turned.height()) < 4000.0, "a turned band stays near the canvas: {turned:?}");
        let flat = style(1, kurbo::Affine::scale(0.0)).clip(kurbo::Affine::IDENTITY, size);
        assert!(flat.is_some(), "a singular matrix still clips (to the tile)");
        let tile = style(3, moved).clip(kurbo::Affine::IDENTITY, size).expect("no-repeat clips").bounding_box();
        assert_eq!(tile, Rect::new(30.0, 25.0, 50.0, 45.0));
        assert!(style(0, moved).clip(kurbo::Affine::IDENTITY, size).is_none(), "repeat: no clip");
    }

    #[test]
    fn gpu_a_repeat_x_pattern_paints_only_its_band() {
        let Some(mut tile) = gpu_canvas(20) else { return eprintln!("no ACDE_TEST_GPU / GPU: skipped") };
        put(&mut tile, &tile_rgba(), 20, 0, 0);
        let Some(mut canvas) = gpu_canvas(160) else { return };
        canvas.run(&mut OneCanvas(Some(&tile)), &pattern_fill(7, 1, (30.0, 25.0), [0.0, 0.0, 160.0, 160.0]), &[]).expect("repeat-x fill");
        let all = canvas.pixels([0, 0, 160, 160]).expect("read");
        let stray =
            (0..160usize).flat_map(|y| (0..160usize).map(move |x| (x, y))).filter(|&(x, y)| !(25..45).contains(&y) && all[(y * 160 + x) * 4 + 3] > 0).count();
        assert_eq!(stray, 0, "nothing outside the band (±1e7 clip edges left stray spans on the GPU)");
        assert_eq!(&all[(30 * 160 + 31) * 4..(30 * 160 + 31) * 4 + 4], &[255, 0, 0, 255], "the band has the tile");
    }

    fn fill_rect(rgba: [f32; 4], rect: [f32; 4]) -> Vec<u8> {
        let mut ops = vec![4, 0];
        rgba.iter().for_each(|v| ops.extend(v.to_le_bytes()));
        ops.extend([43, 0]);
        rect.iter().for_each(|v| ops.extend(v.to_le_bytes()));
        ops
    }

    fn line(from: (f32, f32), to: (f32, f32)) -> Vec<u8> {
        let mut ops = vec![20, 21];
        ops.extend(from.0.to_le_bytes());
        ops.extend(from.1.to_le_bytes());
        ops.push(22);
        ops.extend(to.0.to_le_bytes());
        ops.extend(to.1.to_le_bytes());
        ops.push(41);
        ops
    }

    #[test]
    fn the_work_of_a_command_is_what_it_covers_on_the_canvas() {
        use crate::gpu::PaintScene;
        use kurbo::{Affine, Line, Stroke};
        let canvas = Rect::new(0.0, 0.0, 100.0, 100.0);
        let mut scene = crate::gpu::Scene::new();
        scene.fill(peniko::Fill::NonZero, Affine::IDENTITY, peniko::Color::BLACK, None, &Rect::new(-10.0, -10.0, 110.0, 110.0));
        scene.fill(peniko::Fill::NonZero, Affine::IDENTITY, peniko::Color::BLACK, None, &Rect::new(200.0, 0.0, 300.0, 100.0));
        scene.stroke(&Stroke::new(1.0), Affine::IDENTITY, peniko::Color::BLACK, None, &Line::new((0.0, 0.0), (100.0, 100.0)));
        scene.stroke(&Stroke::new(1.0), Affine::scale(2.0), peniko::Color::BLACK, None, &Line::new((0.0, 0.0), (50.0, 50.0)));
        let work: Vec<f64> = scene.commands.iter().map(|c| super::work(c, canvas)).collect();
        assert_eq!(work[0], super::COMMAND_PX + 10_000.0, "a fill: the canvas pixels it covers");
        assert_eq!(work[1], super::COMMAND_PX, "a fill off the canvas: only the command");
        let along = 2.0_f64.sqrt() * 100.0 * 2.0 * (1.5 + super::TILE_PX);
        assert!((work[2] - super::COMMAND_PX - along).abs() < 1.0, "a thin diagonal line: its length, not its box: {}", work[2]);
        assert!(work[3] > work[2] && work[3] < work[2] * 1.5, "a scaled line counts its scaled length and width: {} vs {}", work[3], work[2]);
    }

    #[test]
    fn only_work_that_outlives_a_frame_is_carried_and_a_clear_forgets_it() {
        let mut canvas = Canvas::new((100.0, 100.0));
        canvas.run(&mut NoEnv, &fill_rect([1.0, 0.0, 0.0, 0.5], [0.0, 0.0, 50.0, 50.0]), &[]).expect("fill");
        assert_eq!(canvas.work, super::COMMAND_PX + 2500.0);
        assert_eq!(canvas.carried, 0.0, "nothing carried before a frame");
        canvas.run(&mut NoEnv, &line((0.0, 0.0), (10.0, 0.0)), &[]).expect("stroke");
        assert_eq!(canvas.carried, 0.0, "a second run in the same frame carries nothing either");
        canvas.carry();
        assert_eq!(canvas.carried, canvas.work);
        let mut clear = vec![43, 2];
        [0.0f32, 0.0, 100.0, 100.0].iter().for_each(|v| clear.extend(v.to_le_bytes()));
        canvas.run(&mut NoEnv, &clear, &[]).expect("clearRect");
        assert_eq!((canvas.work, canvas.carried, canvas.scene.commands.len()), (0.0, 0.0, 0), "a full clear drops the commands and their work");
    }

    #[test]
    fn gpu_a_flatten_keeps_the_pixels_but_for_rounding_to_eight_bits() {
        let Some(mut flattened) = gpu_canvas(64) else { return eprintln!("no ACDE_TEST_GPU / GPU: skipped") };
        let Some(mut kept) = gpu_canvas(64) else { return };
        let mut flattens = 0;
        for i in 0..40u16 {
            let f = f32::from(i);
            let mut ops = fill_rect([0.9, 0.2, 0.1, 0.3], [0.0, 0.0, 64.0, 64.0]);
            ops.extend(fill_rect([0.1, 0.5, 0.9, 0.2], [0.0, 0.0, 64.0, 64.0]));
            ops.extend(fill_rect([0.0, 0.0, 0.0, 0.08], [0.0, 0.0, 64.0, 64.0]));
            ops.extend(fill_rect([0.2, 0.8, 0.3, 0.6], [(f * 7.0) % 60.0, (f * 5.0) % 60.0, 5.5, 3.25]));
            ops.extend(line(((f * 3.0) % 64.0, 0.0), (64.0 - (f * 11.0) % 64.0, 64.0)));
            let before = flattened.scene.commands.len();
            flattened.run(&mut NoEnv, &ops, &[]).expect("draw");
            kept.run(&mut NoEnv, &ops, &[]).expect("draw");
            flattens += usize::from(flattened.scene.commands.len() < before);
            flattened.carry();
        }
        assert!(flattens >= 5, "the canvas carried over frames was flattened ({flattens} times)");
        assert!(kept.scene.commands.len() > 150, "the canvas without frames kept its commands");
        let premultiplied = |rgba: Vec<u8>| -> Vec<u8> {
            rgba.chunks_exact(4).flat_map(|p| [0, 1, 2].map(|i| ((u32::from(p[i]) * u32::from(p[3]) + 127) / 255) as u8).into_iter().chain([p[3]])).collect()
        };
        let a = premultiplied(flattened.pixels([0, 0, 64, 64]).expect("read"));
        let b = premultiplied(kept.pixels([0, 0, 64, 64]).expect("read"));
        let worst = a.iter().zip(&b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
        assert!(worst <= 2, "the flattened canvas differs by {worst} (premultiplied): more than rounding each flatten to 8 bits");
    }

    fn tile_rgba() -> Vec<u8> {
        (0..20 * 20).flat_map(|i| if i % 20 < 10 { [255, 0, 0, 255] } else { [0, 255, 0, 255] }).collect()
    }

    #[test]
    fn crop_takes_the_rows_and_columns_of_the_rectangle() {
        let rgba: Vec<u8> = (0..3 * 2).flat_map(|i| [i, i, i, 255]).collect();
        assert_eq!(crop(&rgba, 3, [1, 0, 2, 2]), [1, 1, 1, 255, 2, 2, 2, 255, 4, 4, 4, 255, 5, 5, 5, 255]);
        assert_eq!(crop(&rgba, 3, [0, 0, 3, 2]), rgba);
    }
}
