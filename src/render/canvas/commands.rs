use std::sync::Arc;

use kurbo::{Affine, BezPath, Cap, Join, Point, Rect, RoundedRect, RoundedRectRadii, Shape, Stroke, Vec2};
use peniko::{BlendMode, Color, Compose, Fill, Gradient, ImageQuality, Mix};

use super::{Canvas, Env, Font, Pattern, Shadow, Source, Spacing, Style};
use crate::gpu::{PaintScene, Scene};
use crate::render::error::{Error, Result};

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let bytes = self.buf.get(self.pos..self.pos + n).ok_or_else(|| Error::new("canvas: truncated"))?;
        self.pos += n;
        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn f(&mut self) -> Result<f64> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()).into())
    }

    fn fs<const N: usize>(&mut self) -> Result<[f64; N]> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = self.f()?;
        }
        Ok(out)
    }

    fn str(&mut self) -> Result<&'a str> {
        let len = self.u32()? as usize;
        std::str::from_utf8(self.take(len)?).map_err(|e| Error::new(format!("canvas: {e}")))
    }

    fn color(&mut self) -> Result<Color> {
        let [r, g, b, a] = self.fs::<4>()?;
        Ok(Color::new([r as f32, g as f32, b as f32, a as f32]))
    }

    fn paint(&mut self) -> Result<Painted> {
        let kind = self.u8()?;
        let gradient = match kind {
            0 => return Ok(Painted::Paint(crate::gpu::Paint::from(self.color()?))),
            3 => {
                let (kind, id, repeat) = (self.u8()?, self.u32()?, self.u8()?);
                let [a, b, c, d, e, f] = self.fs::<6>()?;
                return Ok(Painted::Pattern { kind, id, repeat, matrix: Affine::new([a, b, c, d, e, f]) });
            }
            1 => {
                let [x0, y0, x1, y1] = self.fs::<4>()?;
                Gradient::new_linear((x0, y0), (x1, y1))
            }
            2 => {
                let [x0, y0, r0, x1, y1, r1] = self.fs::<6>()?;
                Gradient::new_two_point_radial((x0, y0), r0 as f32, (x1, y1), r1 as f32)
            }
            k => return Err(Error::new(format!("canvas: unknown paint {k}"))),
        };
        let n = self.u32()? as usize;
        let mut stops = Vec::with_capacity(n);
        for _ in 0..n {
            let offset = self.f()? as f32;
            stops.push((offset, self.color()?));
        }
        Ok(Painted::Paint(crate::gpu::Paint::Gradient(gradient.with_stops(stops.as_slice()))))
    }
}

enum Painted {
    Paint(crate::gpu::Paint),
    Pattern { kind: u8, id: u32, repeat: u8, matrix: Affine },
}

impl Canvas {
    pub(super) fn record(&mut self, env: &mut dyn Env, ops: &[u8], attached: &[u8]) -> Result<()> {
        let mut r = Reader { buf: ops, pos: 0 };
        while r.pos < ops.len() {
            match r.u8()? {
                1 => self.save(),
                2 => self.restore(),
                3 => {
                    let [a, b, c, d, e, f] = r.fs::<6>()?;
                    self.state.transform = Affine::new([a, b, c, d, e, f]);
                }
                4 => {
                    if let Some(style) = Self::style(r.paint()?, env) {
                        self.state.fill = style;
                    }
                }
                5 => {
                    if let Some(style) = Self::style(r.paint()?, env) {
                        self.state.stroke_paint = style;
                    }
                }
                13 => {
                    let color = r.color()?;
                    let [blur, x, y] = r.fs::<3>()?;
                    if [blur, x, y].iter().all(|v| v.is_finite()) && blur >= 0.0 {
                        self.state.shadow = Shadow { color, blur, offset: Vec2::new(x, y) };
                    }
                }
                6 => {
                    let w = r.f()?;
                    if w.is_finite() && w > 0.0 {
                        self.state.stroke.width = w;
                    }
                }
                7 => {
                    let (cap, join, miter) = (r.u8()?, r.u8()?, r.f()?);
                    let cap = [Cap::Butt, Cap::Round, Cap::Square].get(cap as usize).copied().unwrap_or(Cap::Butt);
                    let join = [Join::Miter, Join::Round, Join::Bevel].get(join as usize).copied().unwrap_or(Join::Miter);
                    let s = &mut self.state.stroke;
                    (s.start_cap, s.end_cap, s.join) = (cap, cap, join);
                    if miter.is_finite() && miter > 0.0 {
                        s.miter_limit = miter;
                    }
                }
                8 => {
                    let n = r.u32()? as usize;
                    let mut dashes = Vec::with_capacity(n);
                    for _ in 0..n {
                        dashes.push(r.f()?);
                    }
                    let offset = r.f()?;
                    let s = std::mem::replace(&mut self.state.stroke, Stroke::new(1.0));
                    self.state.stroke = s.with_dashes(offset, dashes);
                }
                9 => {
                    let a = r.f()?;
                    if (0.0..=1.0).contains(&a) {
                        self.state.alpha = a as f32;
                    }
                }
                10 => self.state.blend = Self::blend(r.u8()?),
                11 => {
                    if let Some(font) = Font::parse(r.str()?) {
                        self.state.font = Font { spacing: self.state.font.spacing, ..font };
                    }
                }
                15 => self.state.font.spacing = Spacing::new(r.f()?, r.f()?, r.u8()?),
                16 => self.state.smoothing = Self::smoothing(r.u8()?),
                14 => self.state.filter = Self::filter(&mut r)?,
                12 => {
                    self.state.align = r.u8()?;
                    self.state.baseline = r.u8()?;
                    self.state.rtl = r.u8()? == 2;
                }
                20 => self.path = BezPath::new(),
                21 => {
                    let [x, y] = r.fs::<2>()?;
                    self.path.move_to(self.state.transform * Point::new(x, y));
                }
                22 => {
                    let [x, y] = r.fs::<2>()?;
                    self.line_to(self.state.transform * Point::new(x, y));
                }
                23 => {
                    let [cx, cy, x, y] = r.fs::<4>()?;
                    let t = self.state.transform;
                    self.ensure_start(t * Point::new(cx, cy));
                    self.path.quad_to(t * Point::new(cx, cy), t * Point::new(x, y));
                }
                24 => {
                    let [c1x, c1y, c2x, c2y, x, y] = r.fs::<6>()?;
                    let t = self.state.transform;
                    self.ensure_start(t * Point::new(c1x, c1y));
                    self.path.curve_to(t * Point::new(c1x, c1y), t * Point::new(c2x, c2y), t * Point::new(x, y));
                }
                25 => {
                    let [x, y, radius, a0, a1] = r.fs::<5>()?;
                    let ccw = r.u8()? != 0;
                    self.ellipse(Point::new(x, y), (radius, radius), 0.0, a0, a1, ccw);
                }
                26 => {
                    let [x1, y1, x2, y2, radius] = r.fs::<5>()?;
                    self.arc_to(Point::new(x1, y1), Point::new(x2, y2), radius);
                }
                27 => {
                    let [x, y, rx, ry, rotation, a0, a1] = r.fs::<7>()?;
                    let ccw = r.u8()? != 0;
                    self.ellipse(Point::new(x, y), (rx, ry), rotation, a0, a1, ccw);
                }
                28 => {
                    let [x, y, w, h] = r.fs::<4>()?;
                    self.append(Rect::new(x, y, x + w, y + h).path_elements(Scene::TOLERANCE));
                    self.path.move_to(self.state.transform * Point::new(x, y));
                }
                29 => {
                    let [x, y, w, h, tl, tr, br, bl] = r.fs::<8>()?;
                    let rect = Rect::new(x, y, x + w, y + h).abs();
                    let shape = RoundedRect::from_rect(rect, RoundedRectRadii::new(tl, tr, br, bl));
                    self.append(shape.path_elements(Scene::TOLERANCE));
                    self.path.move_to(self.state.transform * Point::new(x, y));
                }
                30 => self.close_path(),
                31 => {
                    let d = r.str()?;
                    let [a, b, c, dd, e, f] = r.fs::<6>()?;
                    let mut path = Self::svg_path(d);
                    path.apply_affine(Affine::new([a, b, c, dd, e, f]));
                    self.append(path.elements().iter().copied());
                }
                40 => {
                    let rule = Self::rule(r.u8()?);
                    let path = std::mem::take(&mut self.path);
                    self.fill(&path, rule);
                    self.path = path;
                }
                41 => {
                    let path = std::mem::take(&mut self.path);
                    self.stroke(&path);
                    self.path = path;
                }
                42 => {
                    let rule = Self::rule(r.u8()?);
                    let path = self.path.clone();
                    self.scene().push_clip_layer(rule, Affine::IDENTITY, &path);
                    self.state.clips.push((path, rule));
                    self.state.own += 1;
                }
                43 => {
                    let kind = r.u8()?;
                    let [x, y, w, h] = r.fs::<4>()?;
                    let mut rect = Rect::new(x, y, x + w, y + h).to_path(Scene::TOLERANCE);
                    rect.apply_affine(self.state.transform);
                    match kind {
                        0 => {
                            if self.opaque_fill() && self.covers_canvas(&rect) {
                                self.drop_commands();
                            }
                            self.fill(&rect, Fill::NonZero)
                        }
                        1 => self.stroke(&rect),
                        _ => self.clear(&rect),
                    }
                }
                44 => {
                    let kind = r.u8()?;
                    let text = r.str()?;
                    let [x, y, max] = r.fs::<3>()?;
                    self.text(env, text, Point::new(x, y), max, kind == 1);
                }
                45 => {
                    let (kind, id) = (r.u8()?, r.u32()?);
                    let [sx, sy, sw, sh, dx, dy, dw, dh] = r.fs::<8>()?;
                    if let Some(src) = env.source(kind, id) {
                        self.draw_image(&src, Rect::new(sx, sy, sw, sh), Rect::new(dx, dy, dw, dh));
                    }
                }
                46 => {
                    let [dx, dy, x, y, w, h] = r.fs::<6>()?;
                    let (width, height) = (r.u32()?, r.u32()?);
                    let data = r.take(width as usize * height as usize * 4)?;
                    self.put_image_data(data, (width, height), Point::new(dx, dy), Rect::new(x, y, x + w, y + h));
                }
                47 => self.restart(None),
                48 => {
                    let [dx, dy, x, y, w, h] = r.fs::<6>()?;
                    let (width, height) = (r.u32()?, r.u32()?);
                    let data = attached.get(..width as usize * height as usize * 4).ok_or_else(|| Error::new("canvas: truncated image data"))?;
                    self.put_image_data(data, (width, height), Point::new(dx, dy), Rect::new(x, y, x + w, y + h));
                }
                op => return Err(Error::new(format!("canvas: unknown command {op}"))),
            }
        }
        if self.scene.commands.len() > Self::max_commands() {
            self.flatten();
        }
        Ok(())
    }

    fn smoothing(quality: u8) -> ImageQuality {
        [ImageQuality::Low, ImageQuality::Medium, ImageQuality::Medium, ImageQuality::High].get(quality as usize).copied().unwrap_or_default()
    }

    fn rule(rule: u8) -> Fill {
        match rule {
            1 => Fill::EvenOdd,
            _ => Fill::NonZero,
        }
    }

    fn blend(op: u8) -> BlendMode {
        const COMPOSE: [Compose; 11] = [
            Compose::SrcOver,
            Compose::SrcIn,
            Compose::SrcOut,
            Compose::SrcAtop,
            Compose::DestOver,
            Compose::DestIn,
            Compose::DestOut,
            Compose::DestAtop,
            Compose::Plus,
            Compose::Copy,
            Compose::Xor,
        ];
        const MIX: [Mix; 15] = [
            Mix::Multiply,
            Mix::Screen,
            Mix::Overlay,
            Mix::Darken,
            Mix::Lighten,
            Mix::ColorDodge,
            Mix::ColorBurn,
            Mix::HardLight,
            Mix::SoftLight,
            Mix::Difference,
            Mix::Exclusion,
            Mix::Hue,
            Mix::Saturation,
            Mix::Color,
            Mix::Luminosity,
        ];
        match op as usize {
            i if i < COMPOSE.len() => BlendMode::new(Mix::Normal, COMPOSE[i]),
            i => MIX.get(i - COMPOSE.len()).map_or(BlendMode::default(), |&m| BlendMode::new(m, Compose::SrcOver)),
        }
    }

    fn filter(r: &mut Reader) -> Result<Option<Arc<crate::gpu::Filter>>> {
        use crate::gpu::{ColorMatrix, DropShadow, FilterEffect, GaussianBlur};
        let n = r.u32()?;
        let mut effects = Vec::with_capacity(n as usize);
        for _ in 0..n {
            let kind = r.u8()?;
            let a = r.f()? as f32;
            let effect: FilterEffect = match kind {
                0 => GaussianBlur { std_deviation: a }.into(),
                1 => ColorMatrix::brightness(a).into(),
                2 => ColorMatrix::contrast(a).into(),
                3 => ColorMatrix::grayscale(a).into(),
                4 => ColorMatrix::hue_rotate(a).into(),
                5 => ColorMatrix::invert(a).into(),
                6 => ColorMatrix::opacity(a).into(),
                7 => ColorMatrix::saturate(a).into(),
                8 => ColorMatrix::sepia(a).into(),
                _ => {
                    let [dy, blur] = r.fs::<2>()?;
                    let color = r.color()?;
                    DropShadow { dx: a, dy: dy as f32, std_deviation: blur as f32 / 2.0, color }.into()
                }
            };
            effects.push(effect);
        }
        Ok((!effects.is_empty()).then(|| Arc::new(effects.into_iter().collect())))
    }

    fn style(painted: Painted, env: &dyn Env) -> Option<Style> {
        let (kind, id, repeat, matrix) = match painted {
            Painted::Paint(paint) => return Some(Style { paint, pattern: None }),
            Painted::Pattern { kind, id, repeat, matrix } => (kind, id, repeat, matrix),
        };
        let Source::Raster(mut brush) = env.source(kind, id)? else { return None };
        let size = (f64::from(brush.image.width), f64::from(brush.image.height));
        let extend = |on: bool| if on { peniko::Extend::Repeat } else { peniko::Extend::Pad };
        brush.sampler.x_extend = extend(matches!(repeat, 0 | 1));
        brush.sampler.y_extend = extend(matches!(repeat, 0 | 2));
        Some(Style {
            paint: crate::gpu::Paint::Image(brush),
            pattern: Some(Pattern { size, matrix: if matrix.is_finite() { matrix } else { Default::default() }, repeat }),
        })
    }
}
