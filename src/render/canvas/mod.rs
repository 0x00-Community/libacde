use std::sync::Arc;

use crate::gpu::{GpuImage, PaintScene, Scene};
use acdom::BaseDocument;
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

const JPEG_QUALITY: f64 = 0.92;

pub struct Encoded {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

impl Encoded {
    pub fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.mime, base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &self.bytes))
    }
}

pub fn encode_image(width: u32, height: u32, rgba: &[u8], kind: &str, quality: f64) -> Option<Encoded> {
    let quality = (0.0..=1.0).contains(&quality).then_some(quality);
    match kind.to_ascii_lowercase().as_str() {
        "image/jpeg" => encode_jpeg(width, height, rgba, quality.unwrap_or(JPEG_QUALITY)).map(|bytes| Encoded { mime: "image/jpeg", bytes }),
        "image/webp" => encode_webp(width, height, rgba).map(|bytes| Encoded { mime: "image/webp", bytes }),
        _ => encode_png(width, height, rgba).map(|bytes| Encoded { mime: "image/png", bytes }),
    }
}

fn encode_jpeg(width: u32, height: u32, rgba: &[u8], quality: f64) -> Option<Vec<u8>> {
    let mut rgb = Vec::with_capacity(rgba.len() / 4 * 3);
    for pixel in rgba.as_chunks::<4>().0 {
        let alpha = u32::from(pixel[3]);
        rgb.extend(pixel[..3].iter().map(|&c| ((u32::from(c) * alpha + 127) / 255) as u8));
    }
    let level = ((quality * 100.0).round() as u8).max(1);
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, level).encode(&rgb, width, height, image::ExtendedColorType::Rgb8).ok()?;
    Some(out)
}

fn encode_webp(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    image::codecs::webp::WebPEncoder::new_lossless(&mut out).encode(rgba, width, height, image::ExtendedColorType::Rgba8).ok()?;
    Some(out)
}

fn crop(rgba: &[u8], width: u32, [x, y, w, h]: [u32; 4]) -> Vec<u8> {
    let (stride, row) = (width as usize * 4, w as usize * 4);
    (y as usize..(y + h) as usize).flat_map(|line| &rgba[line * stride + x as usize * 4..][..row]).copied().collect()
}

pub(crate) type TextLayout = acdom::parley::Layout<acdom::node::TextBrush>;

pub(crate) trait Shaper {
    fn shape(&mut self, text: &str, font: &Font, letter: f32, word: f32) -> TextLayout;
}

impl Shaper for BaseDocument {
    fn shape(&mut self, text: &str, font: &Font, letter: f32, word: f32) -> TextLayout {
        self.layout_canvas_text(text, &font.family, font.size, font.weight, font.italic, letter, word)
    }
}

impl Shaper for acdom::CanvasTextShaper {
    fn shape(&mut self, text: &str, font: &Font, letter: f32, word: f32) -> TextLayout {
        let (family, size, weight, italic) = (font.family.as_str(), font.size, font.weight, font.italic);
        self.layout(text, &acdom::CanvasFont { family, size, weight, italic, letter_spacing: letter, word_spacing: word })
    }
}

pub(crate) trait Env: Shaper {
    fn source(&self, kind: u8, id: u32) -> Option<Drawn>;
}

pub(crate) const FOREIGN: &str = "SecurityError: the canvas has been drawn with pixels of another origin and cannot be read";

pub(crate) struct Drawn {
    pub(crate) source: Source,
    pub(crate) foreign: bool,
}

pub(crate) enum Source {
    Raster(peniko::ImageBrush),
    Picture(Arc<Scene>, (f64, f64)),
}

impl Source {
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
    work: f64,
    counted: usize,
    carried: f64,
    floor: usize,
    foreign: bool,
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

    fn clip(&self, user: Affine) -> Option<BezPath> {
        let p = self.pattern.as_ref()?;
        const FAR: f64 = 1e7;
        let (w, h) = p.size;
        let rect = match p.repeat {
            1 => Rect::new(-FAR, 0.0, FAR, h),
            2 => Rect::new(0.0, -FAR, w, FAR),
            3 => Rect::new(0.0, 0.0, w, h),
            _ => return None,
        };
        let mut path = rect.to_path(Scene::TOLERANCE);
        path.apply_affine(user * p.matrix);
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
            work: 0.0,
            counted: 0,
            carried: 0.0,
            floor: 0,
            foreign: false,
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

    pub(crate) fn foreign(&self) -> bool {
        self.foreign
    }

    fn max_commands() -> Option<usize> {
        static MAX: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
        *MAX.get_or_init(|| match std::env::var("ACDE_CANVAS_MAX_COMMANDS").ok().and_then(|v| v.parse::<usize>().ok()) {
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

    pub(crate) fn size_of(doc: &BaseDocument, node: acdom::NodeId) -> (f64, f64) {
        let attr = |name: &str, default: f64| {
            doc.get_node(node).and_then(|n| n.attr(acdom::LocalName::from(name))).and_then(|v| v.trim().parse::<u32>().ok()).map_or(default, f64::from)
        };
        (attr("width", 300.0), attr("height", 150.0))
    }

    pub(crate) fn data_url(&self, kind: &str, quality: f64) -> String {
        self.pixel_size()
            .and_then(|(w, h)| encode_image(w, h, &self.pixels([0, 0, w, h])?, kind, quality))
            .map_or_else(|| "data:,".into(), |encoded| encoded.data_url())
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
        let all = gpu::cpu_raster(Arc::unwrap_or_clone(self.picture()), size)?;
        Some(crop(&all, size.0, rect))
    }

    fn render(&self) -> Option<Arc<GpuImage>> {
        let (w, h) = self.pixel_size()?;
        gpu::draw(Arc::unwrap_or_clone(self.picture()), (w, h), Affine::IDENTITY)
    }

    pub(crate) fn bitmap(&self) -> Option<Arc<GpuImage>> {
        self.bitmap.get_or_init(|| self.render()).clone()
    }

    pub(crate) fn source(&self) -> Source {
        match self.bitmap() {
            Some(image) => Source::Raster(image.brush()),
            None => Source::Picture(self.picture(), self.size),
        }
    }

    pub(crate) fn run(&mut self, env: &mut dyn Env, ops: &[u8]) -> Result<()> {
        if self.pixel_size().is_none() {
            self.drop_commands();
            return Ok(());
        }
        if self.closed > 0 {
            let closed = std::mem::take(&mut self.closed);
            let commands = &mut self.scene().commands;
            commands.truncate(commands.len() - closed);
        }
        let result = self.record(env, ops);
        let open = self.state.clips.len();
        if open > 0 {
            self.scene().commands.extend((0..open).map(|_| crate::gpu::RenderCommand::PopLayer));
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
        let (brush, clip) = (style.brush(t), style.clip(t));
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
        let (brush, clip) = (style.brush(Affine::IDENTITY), style.clip(t));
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
        if ![at.x, at.y, dirty.x0, dirty.y0, dirty.x1, dirty.y1].iter().all(|v| v.is_finite()) || (data.len() as u64) < u64::from(w) * u64::from(h) * 4 {
            return;
        }
        let Some(image) = self.render() else { return };
        let (cw, ch) = (i64::from(image.texture.width()), i64::from(image.texture.height()));
        let dirty = dirty.abs().intersect(Rect::new(0.0, 0.0, f64::from(w), f64::from(h))).round();
        let (dx, dy) = (at.x.trunc() as i64, at.y.trunc() as i64);
        let (x0, y0) = ((dirty.x0 as i64).max(-dx), (dirty.y0 as i64).max(-dy));
        let (x1, y1) = ((dirty.x1 as i64).min(cw - dx), (dirty.y1 as i64).min(ch - dy));
        if x1 > x0 && y1 > y0 {
            gpu::write(&image, data, (w, h), [x0 as u32, y0 as u32], [(x0 + dx) as u32, (y0 + dy) as u32, (x1 - x0) as u32, (y1 - y0) as u32]);
        }
        self.restart(Some(image));
    }

    pub(crate) fn read(&self, x: f64, y: f64, width: f64, height: f64) -> Result<Vec<u8>> {
        if ![x, y, width, height].iter().all(|v| v.is_finite()) || (width * height).abs() > MAX_AREA as f64 {
            return Err(crate::render::error::Error::new("IndexSizeError: getImageData: bad rectangle"));
        }
        self.image_data(Rect::new(x, y, x + width, y + height))
            .ok_or_else(|| crate::render::error::Error::new("QuotaExceededError: getImageData: the image data could not be allocated"))
    }

    fn image_data(&self, area: Rect) -> Option<Vec<u8>> {
        let area = area.abs().round();
        let (w, h) = (area.width() as usize, area.height() as usize);
        let mut out = Vec::new();
        let length = w.checked_mul(h)?.checked_mul(4)?;
        out.try_reserve_exact(length).ok()?;
        out.resize(length, 0);
        let Some((cw, ch)) = self.pixel_size() else { return Some(out) };
        let (cw, ch) = (i64::from(cw), i64::from(ch));
        let (x0, y0) = (area.x0 as i64, area.y0 as i64);
        let (from_x, to_x) = (x0.clamp(0, cw), (x0 + w as i64).clamp(0, cw));
        let (from_y, to_y) = (y0.clamp(0, ch), (y0 + h as i64).clamp(0, ch));
        if from_x >= to_x || from_y >= to_y {
            return Some(out);
        }
        let Some(data) = self.pixels([from_x as u32, from_y as u32, (to_x - from_x) as u32, (to_y - from_y) as u32]) else { return Some(out) };
        let row = ((to_x - from_x) * 4) as usize;
        for (i, line) in data.chunks_exact(row).enumerate() {
            let to = (((from_y - y0) as usize + i) * w + (from_x - x0) as usize) * 4;
            out[to..to + row].copy_from_slice(line);
        }
        Some(out)
    }

    fn covers_canvas(&self, rect: &BezPath) -> bool {
        let canvas = Rect::new(0.0, 0.0, self.size.0, self.size.1);
        let t = self.state.transform.as_coeffs();
        self.state.clips.is_empty() && rect.bounding_box().contains_rect(canvas) && rect.elements().len() <= 6 && t[1].abs() < 1e-9 && t[2].abs() < 1e-9
    }

    fn drop_commands(&mut self) {
        self.scene = Arc::new(Scene { tolerance: self.scene.tolerance, commands: Vec::new() });
        self.bitmap.take();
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
        let (brush, clip) = (paint.brush(Affine::IDENTITY), paint.clip(self.state.transform));
        let paint = paint.paint;
        let style = self.state.stroke.clone();
        let glyph_style = if stroke { StyleRef::Stroke(&style) } else { StyleRef::Fill(Fill::NonZero) };
        let height = f64::from(line.metrics().line_height);
        let bounds = transform.transform_rect_bbox(Rect::new(0.0, 0.0, width, height)).inflate(style.width, style.width);
        self.layered(bounds, |s| {
            Self::clipped(s, clip.as_ref(), |s| {
                for item in line.items() {
                    let acdom::parley::PositionedLayoutItem::GlyphRun(run) = item else { continue };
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
        self.layered(t.transform_rect_bbox(dst), |s| {
            s.push_clip_layer(Fill::NonZero, t, &dst);
            match src {
                Source::Raster(brush) => s.draw_image(brush.clone().with_quality(quality).as_ref(), place),
                Source::Picture(picture, _) => s.append_scene((**picture).clone(), place),
            }
            s.pop_layer();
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
        self.bitmap = match image {
            Some(image) if self.state.clips.is_empty() => std::cell::OnceCell::from(Some(image)),
            _ => Default::default(),
        };
        self.forget_work();
    }

    fn restart_cpu(&mut self, size: (u32, u32), rgba: Arc<Vec<u8>>) {
        let image = straight_image(rgba, size);
        let mut scene = Scene::new();
        scene.draw_image(peniko::ImageBrush { image, sampler: peniko::ImageSampler::default() }.as_ref(), Affine::IDENTITY);
        for (path, rule) in &self.state.clips {
            scene.push_clip_layer(*rule, Affine::IDENTITY, path);
        }
        self.scene = Arc::new(scene);
        self.bitmap = Default::default();
        self.forget_work();
    }

    fn extents(line: &acdom::parley::Line<acdom::node::TextBrush>) -> (f64, f64) {
        line.items()
            .filter_map(|item| match item {
                acdom::parley::PositionedLayoutItem::GlyphRun(run) => Some(*run.run().font_metrics()),
                _ => None,
            })
            .fold((0.0, 0.0), |(a, d), m| (f64::max(a, m.ascent.into()), f64::max(d, m.descent.into())))
    }

    fn ink(line: &acdom::parley::Line<acdom::node::TextBrush>) -> Option<Rect> {
        use skrifa::MetadataProvider;
        let baseline = line.metrics().baseline;
        let mut ink: Option<Rect> = None;
        for item in line.items() {
            let acdom::parley::PositionedLayoutItem::GlyphRun(run) = item else { continue };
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
    use super::{Canvas, crop};
    use std::sync::Arc;

    struct NoEnv;

    impl super::Shaper for NoEnv {
        fn shape(&mut self, _: &str, _: &super::Font, _: f32, _: f32) -> super::TextLayout {
            unreachable!("no text in these tests")
        }
    }

    impl super::Env for NoEnv {
        fn source(&self, _: u8, _: u32) -> Option<super::Drawn> {
            None
        }
    }

    fn gpu_canvas(side: u32) -> Option<Canvas> {
        std::env::var_os("ACDE_TEST_GPU")?;
        _ = crate::gpu::Gpu::shared()?.set_compositor(Arc::new(crate::vello::VelloCompositor));
        let canvas = Canvas::new((f64::from(side), f64::from(side)));
        canvas.render().is_some().then_some(canvas)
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
        use kurbo::{Affine, Line, Rect, Stroke};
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
        canvas.run(&mut NoEnv, &fill_rect([1.0, 0.0, 0.0, 0.5], [0.0, 0.0, 50.0, 50.0])).expect("fill");
        assert_eq!(canvas.work, super::COMMAND_PX + 2500.0);
        assert_eq!(canvas.carried, 0.0, "nothing carried before a frame");
        canvas.run(&mut NoEnv, &line((0.0, 0.0), (10.0, 0.0))).expect("stroke");
        assert_eq!(canvas.carried, 0.0, "a second run in the same frame carries nothing either");
        canvas.carry();
        assert_eq!(canvas.carried, canvas.work);
        let mut clear = vec![43, 2];
        [0.0f32, 0.0, 100.0, 100.0].iter().for_each(|v| clear.extend(v.to_le_bytes()));
        canvas.run(&mut NoEnv, &clear).expect("clearRect");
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
            flattened.run(&mut NoEnv, &ops).expect("draw");
            kept.run(&mut NoEnv, &ops).expect("draw");
            flattens += usize::from(flattened.scene.commands.len() < before);
            flattened.carry();
        }
        assert!(flattens >= 5, "the canvas carried over frames was flattened ({flattens} times)");
        assert!(kept.scene.commands.len() > 150, "the canvas without frames kept its commands");
        let premultiplied = |rgba: Vec<u8>| -> Vec<u8> {
            rgba.as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [0, 1, 2].map(|i| ((u32::from(p[i]) * u32::from(p[3]) + 127) / 255) as u8).into_iter().chain([p[3]]))
                .collect()
        };
        let a = premultiplied(flattened.pixels([0, 0, 64, 64]).expect("read"));
        let b = premultiplied(kept.pixels([0, 0, 64, 64]).expect("read"));
        let worst = a.iter().zip(&b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
        assert!(worst <= 2, "the flattened canvas differs by {worst} (premultiplied): more than rounding each flatten to 8 bits");
    }

    #[test]
    fn crop_takes_the_rows_and_columns_of_the_rectangle() {
        let rgba: Vec<u8> = (0..3 * 2).flat_map(|i| [i, i, i, 255]).collect();
        assert_eq!(crop(&rgba, 3, [1, 0, 2, 2]), [1, 1, 1, 255, 2, 2, 2, 255, 4, 4, 4, 255, 5, 5, 5, 255]);
        assert_eq!(crop(&rgba, 3, [0, 0, 3, 2]), rgba);
    }
}

#[cfg(test)]
mod image_data_tests {
    use super::Canvas;

    struct NoEnv;

    impl super::Shaper for NoEnv {
        fn shape(&mut self, _: &str, _: &super::Font, _: f32, _: f32) -> super::TextLayout {
            unreachable!("no text in these tests")
        }
    }

    impl super::Env for NoEnv {
        fn source(&self, _: u8, _: u32) -> Option<super::Drawn> {
            None
        }
    }

    fn put(width: u32, height: u32, data: &[u8]) -> Vec<u8> {
        let mut ops = vec![46];
        [0.0f32, 0.0, 0.0, 0.0, 4.0, 4.0].iter().for_each(|v| ops.extend(v.to_le_bytes()));
        ops.extend(width.to_le_bytes());
        ops.extend(height.to_le_bytes());
        ops.extend(data);
        ops
    }

    #[test]
    fn put_image_data_sizes_past_any_buffer_are_refused_not_wrapped() {
        let mut canvas = Canvas::new((8.0, 8.0));
        for (width, height) in [(u32::MAX, u32::MAX), (1 << 31, 1 << 31), (1 << 31, (1 << 30) - 1), (u32::MAX, 1 << 30)] {
            assert!(canvas.run(&mut NoEnv, &put(width, height, &[0; 64])).is_err(), "{width}x{height}");
        }
        assert!(canvas.run(&mut NoEnv, &put(2, 2, &[255; 16])).is_ok());
    }
}
