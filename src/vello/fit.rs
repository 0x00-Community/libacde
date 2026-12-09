use std::collections::HashMap;
use std::sync::Arc;

use super::{GpuImage, ImageSet};
use crate::gpu::{FillCommand, Paint, RenderCommand, Scene};
use kurbo::{Affine, Rect, Shape};
use wgpu::util::DeviceExt;

pub const LARGE: u32 = 4096;
const ATLAS: u32 = 8192;
const MARGIN: f64 = 2.0;
const MOST_FACTOR: u32 = 256;
const TILE_SLACK: f64 = 0.5;
const USAGE: wgpu::TextureUsages =
    wgpu::TextureUsages::STORAGE_BINDING.union(wgpu::TextureUsages::TEXTURE_BINDING).union(wgpu::TextureUsages::COPY_SRC).union(wgpu::TextureUsages::COPY_DST);

type Key = (u64, u64, [u32; 4], u32);

#[derive(Default)]
pub struct Fit {
    shrink: Option<(wgpu::ComputePipeline, wgpu::BindGroupLayout)>,
    last: HashMap<Key, Arc<GpuImage>>,
    used: HashMap<Key, Arc<GpuImage>>,
    last_uploads: HashMap<u64, Arc<GpuImage>>,
    uploads: HashMap<u64, Arc<GpuImage>>,
}

struct Cut {
    rect: [u32; 4],
    factor: u32,
    tiled: bool,
}

enum Cutting {
    Unseen,
    Whole,
    Cut(Cut),
}

enum Source {
    Gpu(Arc<GpuImage>),
    Pixels(peniko::ImageData),
}

impl Fit {
    pub fn has_large(scene: &Scene, images: &ImageSet) -> bool {
        scene.commands.iter().any(|c| matches!(c, RenderCommand::Fill(f) if Self::large(&f.brush, images).is_some()))
    }

    fn large(paint: &Paint, images: &ImageSet) -> Option<Source> {
        let Paint::Image(brush) = paint else { return None };
        let image = &brush.image;
        if image.width <= LARGE && image.height <= LARGE {
            return None;
        }
        if let Some(gpu) = images.find(image.data.id()) {
            return Some(Source::Gpu(gpu));
        }
        let pixels = image.format == peniko::ImageFormat::Rgba8
            && image.alpha_type == peniko::ImageAlphaType::Alpha
            && image.data.data().len() as u64 >= u64::from(image.width) * u64::from(image.height) * 4;
        (pixels && (image.width > ATLAS || image.height > ATLAS)).then(|| Source::Pixels(image.clone()))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn scene(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: Scene,
        place: Affine,
        view: Rect,
        images: &Arc<ImageSet>,
        encoder: &mut Option<wgpu::CommandEncoder>,
    ) -> Scene {
        if !Self::has_large(&scene, images) {
            return scene;
        }
        let mut scene = scene;
        for command in &mut scene.commands {
            let RenderCommand::Fill(fill) = command else { continue };
            let Some(source) = Self::large(&fill.brush, images) else { continue };
            let Paint::Image(brush) = &fill.brush else { continue };
            let size = (brush.image.width, brush.image.height);
            match Self::cut(fill, place, view, size, &brush.sampler) {
                Cutting::Whole => continue,
                Cutting::Unseen => fill.brush = Paint::Solid(peniko::Color::TRANSPARENT),
                Cutting::Cut(cut) => {
                    let crop = match source {
                        Source::Gpu(image) => self.crop(device, &image, &cut, images, encoder),
                        Source::Pixels(pixels) => match self.upload(device, queue, &pixels, images) {
                            Some(image) => self.crop(device, &image, &cut, images, encoder),
                            None => self.crop_pixels(device, queue, &pixels, &cut, images),
                        },
                    };
                    let mut fitted = crop.brush();
                    let [x, y, w, h] = cut.rect;
                    let scale = if cut.tiled {
                        fitted.sampler = brush.sampler;
                        Affine::scale_non_uniform(f64::from(w) / f64::from(crop.texture.width()), f64::from(h) / f64::from(crop.texture.height()))
                    } else {
                        fitted.sampler = peniko::ImageSampler { x_extend: peniko::Extend::Pad, y_extend: peniko::Extend::Pad, ..brush.sampler };
                        Affine::scale(f64::from(cut.factor))
                    };
                    let inner = fill.brush_transform.unwrap_or(Affine::IDENTITY);
                    fill.brush_transform = Some(inner * Affine::translate((f64::from(x), f64::from(y))) * scale);
                    fill.brush = Paint::Image(fitted);
                }
            }
        }
        scene
    }

    pub fn done(&mut self) {
        self.last = std::mem::take(&mut self.used);
        self.last_uploads = std::mem::take(&mut self.uploads);
    }

    fn cut(fill: &FillCommand, place: Affine, view: Rect, (width, height): (u32, u32), sampler: &peniko::ImageSampler) -> Cutting {
        let to_view = place * fill.transform * fill.brush_transform.unwrap_or(Affine::IDENTITY);
        if to_view.determinant().abs() < 1e-12 || !to_view.is_finite() {
            return Cutting::Unseen;
        }
        let shown = (place * fill.transform).transform_rect_bbox(fill.shape.bounding_box()).intersect(view);
        if shown.width() <= 0.0 || shown.height() <= 0.0 {
            return Cutting::Unseen;
        }
        let back = to_view.inverse();
        let [a, b, c, d, _, _] = back.as_coeffs();
        let step = f64::hypot(a, b).min(f64::hypot(c, d));
        let seen = back.transform_rect_bbox(shown);
        let whole = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
        let repeats = |extend: peniko::Extend, from: f64, to: f64, side: f64| extend != peniko::Extend::Pad && (from < -TILE_SLACK || to > side + TILE_SLACK);
        let tiled = repeats(sampler.x_extend, seen.x0, seen.x1, whole.x1) || repeats(sampler.y_extend, seen.y0, seen.y1, whole.y1);
        if tiled && width <= ATLAS && height <= ATLAS {
            return Cutting::Whole;
        }
        let mut factor = if step >= 2.0 { 1u32 << (step.log2().floor() as u32).min(MOST_FACTOR.trailing_zeros()) } else { 1 };
        loop {
            let reach = MARGIN * f64::from(factor);
            let rect = if tiled { whole } else { seen.inflate(reach, reach).intersect(whole).expand() };
            if rect.width() <= 0.0 || rect.height() <= 0.0 {
                return Cutting::Unseen;
            }
            let side = |v: f64| (v / f64::from(factor)).ceil();
            if (side(rect.width()) <= f64::from(LARGE) && side(rect.height()) <= f64::from(LARGE)) || factor >= MOST_FACTOR {
                return Cutting::Cut(Cut { rect: [rect.x0 as u32, rect.y0 as u32, rect.width() as u32, rect.height() as u32], factor, tiled });
            }
            factor *= 2;
        }
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, pixels: &peniko::ImageData, images: &Arc<ImageSet>) -> Option<Arc<GpuImage>> {
        let id = pixels.data.id();
        if let Some(kept) = self.uploads.get(&id).or_else(|| self.last_uploads.get(&id)).cloned() {
            self.uploads.insert(id, kept.clone());
            return Some(kept);
        }
        let most = device.limits().max_texture_dimension_2d;
        if pixels.width > most || pixels.height > most {
            return None;
        }
        let texture = super::texture(device, (pixels.width, pixels.height), USAGE, "acde large image");
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            pixels.data.data(),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(pixels.width * 4), rows_per_image: Some(pixels.height) },
            wgpu::Extent3d { width: pixels.width, height: pixels.height, depth_or_array_layers: 1 },
        );
        let image = GpuImage::new(texture, images);
        self.uploads.insert(id, image.clone());
        Some(image)
    }

    fn crop_pixels(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, pixels: &peniko::ImageData, cut: &Cut, images: &Arc<ImageSet>) -> Arc<GpuImage> {
        let key = (pixels.data.id(), 0, cut.rect, cut.factor);
        if let Some(kept) = self.used.get(&key).or_else(|| self.last.get(&key)).cloned() {
            self.used.insert(key, kept.clone());
            return kept;
        }
        let (rgba, size) = shrunk(pixels.data.data(), pixels.width, cut);
        let texture = super::texture(device, size, USAGE, "acde image crop");
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size.0 * 4), rows_per_image: Some(size.1) },
            wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        );
        let crop = GpuImage::new(texture, images);
        self.used.insert(key, crop.clone());
        crop
    }

    fn crop(
        &mut self,
        device: &wgpu::Device,
        image: &Arc<GpuImage>,
        cut: &Cut,
        images: &Arc<ImageSet>,
        encoder: &mut Option<wgpu::CommandEncoder>,
    ) -> Arc<GpuImage> {
        let key = (image.id(), image.generation(), cut.rect, cut.factor);
        if let Some(kept) = self.used.get(&key).or_else(|| self.last.get(&key)).cloned() {
            self.used.insert(key, kept.clone());
            return kept;
        }
        image.settle();
        let [x, y, w, h] = cut.rect;
        let size = (w.div_ceil(cut.factor), h.div_ceil(cut.factor));
        let texture = super::texture(device, size, USAGE, "acde image crop");
        let encoder = encoder.get_or_insert_with(|| device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("acde image crop") }));
        if cut.factor == 1 {
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo { texture: &image.texture, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
        } else {
            let (pipeline, layout) = self.shrink_pipeline(device);
            let mut bytes = Vec::with_capacity(32);
            for v in [x, y, x + w, y + h, cut.factor, 0, 0, 0] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("acde image shrink"),
                contents: &bytes,
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let input = image.texture.create_view(&wgpu::TextureViewDescriptor::default());
            let output = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("acde image shrink"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&input) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&output) },
                    wgpu::BindGroupEntry { binding: 2, resource: params.as_entire_binding() },
                ],
            });
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("acde image shrink"), timestamp_writes: None });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
        }
        let crop = GpuImage::new(texture, images);
        self.used.insert(key, crop.clone());
        crop
    }

    fn shrink_pipeline(&mut self, device: &wgpu::Device) -> (wgpu::ComputePipeline, wgpu::BindGroupLayout) {
        let (pipeline, layout) = self.shrink.get_or_insert_with(|| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("acde image shrink"),
                source: wgpu::ShaderSource::Wgsl(include_str!("shrink.wgsl").into()),
            });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("acde image shrink"),
                layout: None,
                module: &module,
                entry_point: Some("shrink"),
                compilation_options: Default::default(),
                cache: super::pipelines::of(device).as_ref(),
            });
            let layout = pipeline.get_bind_group_layout(0);
            (pipeline, layout)
        });
        (pipeline.clone(), layout.clone())
    }
}

fn shrunk(rgba: &[u8], width: u32, cut: &Cut) -> (Vec<u8>, (u32, u32)) {
    let [x, y, w, h] = cut.rect;
    let factor = cut.factor;
    let size = (w.div_ceil(factor), h.div_ceil(factor));
    let at = |px: u32, py: u32| (py as usize * width as usize + px as usize) * 4;
    let mut out = Vec::with_capacity(size.0 as usize * size.1 as usize * 4);
    if factor == 1 {
        for row in y..y + h {
            out.extend_from_slice(&rgba[at(x, row)..at(x + w, row)]);
        }
        return (out, size);
    }
    for oy in 0..size.1 {
        let (y0, y1) = (y + oy * factor, (y + (oy + 1) * factor).min(y + h));
        for ox in 0..size.0 {
            let (x0, x1) = (x + ox * factor, (x + (ox + 1) * factor).min(x + w));
            let mut sum = [0.0f64; 4];
            for row in y0..y1 {
                for p in rgba[at(x0, row)..at(x1, row)].as_chunks::<4>().0 {
                    let alpha = f64::from(p[3]) / 255.0;
                    for (s, c) in sum.iter_mut().zip(&p[..3]) {
                        *s += f64::from(*c) * alpha;
                    }
                    sum[3] += alpha;
                }
            }
            let count = f64::from((x1 - x0) * (y1 - y0));
            if sum[3] > 0.0 {
                let [r, g, b, a] = sum;
                out.extend([r / a, g / a, b / a, a / count * 255.0].map(|v| v.round().clamp(0.0, 255.0) as u8));
            } else {
                out.extend([0; 4]);
            }
        }
    }
    (out, size)
}

#[cfg(test)]
mod tests {
    use super::{Cut, shrunk};

    #[test]
    fn a_crop_at_full_size_copies_its_rows() {
        let rgba: Vec<u8> = (0..4 * 3 * 4).map(|v| v as u8).collect();
        let (out, size) = shrunk(&rgba, 4, &Cut { rect: [1, 1, 2, 2], factor: 1, tiled: false });
        assert_eq!(size, (2, 2));
        assert_eq!(out, [20, 21, 22, 23, 24, 25, 26, 27, 36, 37, 38, 39, 40, 41, 42, 43]);
    }

    #[test]
    fn a_shrunk_crop_averages_premultiplied_and_keeps_partial_blocks() {
        let mut rgba = Vec::new();
        for _ in 0..2 {
            rgba.extend([255, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 255]);
        }
        let (out, size) = shrunk(&rgba, 3, &Cut { rect: [0, 0, 3, 2], factor: 2, tiled: false });
        assert_eq!(size, (2, 1));
        assert_eq!(out, [255, 0, 0, 128, 0, 255, 0, 255], "a transparent pixel adds no colour; the last block is one column wide");
    }
}
