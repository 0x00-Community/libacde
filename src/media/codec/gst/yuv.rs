use gstreamer as gst;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::VideoFrameExt;

const ONE: f64 = 65536.0;
const HALF: i32 = 1 << 15;

struct Coefficients {
    luma: i32,
    luma_offset: i32,
    red_v: i32,
    green_u: i32,
    green_v: i32,
    blue_u: i32,
}

fn coefficients(colorimetry: gst_video::VideoColorimetry) -> Coefficients {
    let (kr, kb) = match colorimetry.matrix() {
        gst_video::VideoColorMatrix::Bt709 => (0.2126, 0.0722),
        gst_video::VideoColorMatrix::Bt2020 => (0.2627, 0.0593),
        gst_video::VideoColorMatrix::Smpte240m => (0.212, 0.087),
        gst_video::VideoColorMatrix::Fcc => (0.30, 0.11),
        _ => (0.299, 0.114),
    };
    let full = colorimetry.range() == gst_video::VideoColorRange::Range0_255;
    let (luma, chroma, luma_offset) = if full { (1.0, 1.0, 0) } else { (255.0 / 219.0, 255.0 / 224.0, 16) };
    let kg = 1.0 - kr - kb;
    let fixed = |v: f64| (v * ONE).round() as i32;
    Coefficients {
        luma: fixed(luma),
        luma_offset,
        red_v: fixed(2.0 * (1.0 - kr) * chroma),
        green_u: fixed(-2.0 * (1.0 - kb) * kb / kg * chroma),
        green_v: fixed(-2.0 * (1.0 - kr) * kr / kg * chroma),
        blue_u: fixed(2.0 * (1.0 - kb) * chroma),
    }
}

fn channel(value: i32) -> u8 {
    ((value + HALF) >> 16).clamp(0, 255) as u8
}

pub(super) fn rgba(sample: &gst::Sample) -> Option<(u32, u32, Vec<u8>)> {
    let (buffer, caps) = (sample.buffer()?, sample.caps()?);
    let info = gst_video::VideoInfo::from_caps(caps).ok()?;
    let frame = gst_video::VideoFrameRef::from_buffer_ref_readable(buffer, &info).ok()?;
    let (width, height) = (info.width() as usize, info.height() as usize);
    let k = coefficients(info.colorimetry());
    let strides = frame.info().stride();
    let luma = frame.plane_data(0).ok()?;
    let mut out = vec![0u8; width * height * 4];
    let (u_plane, v_plane, interleaved) = match info.format() {
        gst_video::VideoFormat::I420 => (frame.plane_data(1).ok()?, frame.plane_data(2).ok()?, None),
        gst_video::VideoFormat::Yv12 => (frame.plane_data(2).ok()?, frame.plane_data(1).ok()?, None),
        gst_video::VideoFormat::Nv12 => {
            let uv = frame.plane_data(1).ok()?;
            (uv, uv, Some(0))
        }
        gst_video::VideoFormat::Nv21 => {
            let vu = frame.plane_data(1).ok()?;
            (vu, vu, Some(1))
        }
        _ => return None,
    };
    let (y_stride, u_stride, v_stride) = (strides[0] as usize, strides[1] as usize, strides[if interleaved.is_some() { 1 } else { 2 }] as usize);
    for (row, pixels) in out.chunks_exact_mut(width * 4).enumerate() {
        let ys = luma.get(row * y_stride..row * y_stride + width)?;
        let chroma_row = row / 2;
        for (x, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (u, v) = match interleaved {
                Some(first) => {
                    let at = chroma_row * u_stride + (x / 2) * 2;
                    let pair = u_plane.get(at..at + 2)?;
                    (pair[first], pair[1 - first])
                }
                None => (*u_plane.get(chroma_row * u_stride + x / 2)?, *v_plane.get(chroma_row * v_stride + x / 2)?),
            };
            let y = (i32::from(ys[x]) - k.luma_offset) * k.luma;
            let (u, v) = (i32::from(u) - 128, i32::from(v) - 128);
            pixel.copy_from_slice(&[channel(y + k.red_v * v), channel(y + k.green_u * u + k.green_v * v), channel(y + k.blue_u * u), 255]);
        }
    }
    Some((width as u32, height as u32, out))
}

fn weights(colorimetry: gst_video::VideoColorimetry) -> (f64, f64) {
    match colorimetry.matrix() {
        gst_video::VideoColorMatrix::Bt709 => (0.2126, 0.0722),
        gst_video::VideoColorMatrix::Bt2020 => (0.2627, 0.0593),
        _ => (0.299, 0.114),
    }
}

pub(super) fn i420(rgba: &[u8], info: &gst_video::VideoInfo) -> Option<gst::Buffer> {
    let (width, height) = (info.width() as usize, info.height() as usize);
    if rgba.len() != width * height * 4 || info.format() != gst_video::VideoFormat::I420 {
        return None;
    }
    let (kr, kb) = weights(info.colorimetry());
    let kg = 1.0 - kr - kb;
    let fixed = |v: f64| (v * ONE).round() as i32;
    let (yr, yg, yb) = (fixed(kr * 219.0 / 255.0), fixed(kg * 219.0 / 255.0), fixed(kb * 219.0 / 255.0));
    let u_scale = 224.0 / 255.0 / (2.0 * (1.0 - kb));
    let v_scale = 224.0 / 255.0 / (2.0 * (1.0 - kr));
    let (ur, ug, ub) = (fixed(-kr * u_scale), fixed(-kg * u_scale), fixed((1.0 - kb) * u_scale));
    let (vr, vg, vb) = (fixed((1.0 - kr) * v_scale), fixed(-kg * v_scale), fixed(-kb * v_scale));
    let mut buffer = gst::Buffer::with_size(info.size()).ok()?;
    {
        let mut frame = gst_video::VideoFrameRef::from_buffer_ref_writable(buffer.get_mut()?, info).ok()?;
        let strides: Vec<usize> = frame.info().stride().iter().map(|s| *s as usize).collect();
        let luma = frame.plane_data_mut(0).ok()?;
        for (row, pixels) in rgba.chunks_exact(width * 4).enumerate() {
            for (x, px) in pixels.as_chunks::<4>().0.iter().enumerate() {
                let (r, g, b) = (i32::from(px[0]), i32::from(px[1]), i32::from(px[2]));
                luma[row * strides[0] + x] = (((yr * r + yg * g + yb * b + HALF) >> 16) + 16).clamp(0, 255) as u8;
            }
        }
        let (chroma_width, chroma_height) = (width.div_ceil(2), height.div_ceil(2));
        let mut u = vec![0u8; chroma_width * chroma_height];
        let mut v = vec![0u8; chroma_width * chroma_height];
        for cy in 0..chroma_height {
            for cx in 0..chroma_width {
                let (mut r, mut g, mut b, mut n) = (0i32, 0i32, 0i32, 0i32);
                for y in cy * 2..(cy * 2 + 2).min(height) {
                    for x in cx * 2..(cx * 2 + 2).min(width) {
                        let at = (y * width + x) * 4;
                        r += i32::from(rgba[at]);
                        g += i32::from(rgba[at + 1]);
                        b += i32::from(rgba[at + 2]);
                        n += 1;
                    }
                }
                let half = n / 2;
                let (r, g, b) = ((r + half) / n, (g + half) / n, (b + half) / n);
                u[cy * chroma_width + cx] = (((ur * r + ug * g + ub * b + HALF) >> 16) + 128).clamp(0, 255) as u8;
                v[cy * chroma_width + cx] = (((vr * r + vg * g + vb * b + HALF) >> 16) + 128).clamp(0, 255) as u8;
            }
        }
        for (plane, values) in [(1usize, &u), (2usize, &v)] {
            let data = frame.plane_data_mut(plane as u32).ok()?;
            for (row, line) in values.chunks_exact(chroma_width).enumerate() {
                data.get_mut(row * strides[plane]..row * strides[plane] + chroma_width)?.copy_from_slice(line);
            }
        }
    }
    Some(buffer)
}

pub(super) fn caps() -> gst::Caps {
    gst::Caps::builder("video/x-raw").field("format", gst::List::new(["I420", "YV12", "NV12", "NV21"])).build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_range_yuv_converts_as_chrome_does() {
        gst::init().expect("GStreamer");
        let at = |name: &str, yuv: [i32; 3]| {
            let k = coefficients(name.parse().expect("a colorimetry"));
            let y = (yuv[0] - k.luma_offset) * k.luma;
            let (u, v) = (yuv[1] - 128, yuv[2] - 128);
            [channel(y + k.red_v * v), channel(y + k.green_u * u + k.green_v * v), channel(y + k.blue_u * u)]
        };
        assert_eq!(at("bt709", [100, 180, 98]), [44, 103, 208], "clip.mp4's colour in Chrome");
        assert_eq!(at("bt601", [100, 180, 98]), [50, 102, 203], "clip.webm's colour in Chrome");
        assert_eq!(at("bt709", [16, 128, 128]), [0, 0, 0]);
        assert_eq!(at("bt709", [235, 128, 128]), [255, 255, 255]);
    }

    #[test]
    fn rgba_goes_to_i420_and_back_within_a_level() {
        gst::init().expect("GStreamer");
        for colorimetry in ["bt709", "bt601"] {
            for colour in [[200u8, 60, 30], [30, 160, 90], [40, 70, 220], [235, 235, 235], [0, 0, 0]] {
                let info = gst_video::VideoInfo::builder(gst_video::VideoFormat::I420, 6, 4)
                    .colorimetry(&colorimetry.parse().expect("colorimetry"))
                    .build()
                    .expect("info");
                let rgba = [colour[0], colour[1], colour[2], 255].repeat(24);
                let buffer = i420(&rgba, &info).expect("converted");
                let caps = info.to_caps().expect("caps");
                let sample = gst::Sample::builder().buffer(&buffer).caps(&caps).build();
                let (_, _, back) = super::rgba(&sample).expect("back");
                for (a, b) in back.as_chunks::<4>().0.iter().flat_map(|p| p[..3].to_vec()).zip(rgba.as_chunks::<4>().0.iter().flat_map(|p| p[..3].to_vec())) {
                    assert!(a.abs_diff(b) <= 1, "{colorimetry} {colour:?}: {a} vs {b}");
                }
            }
        }
    }
}
