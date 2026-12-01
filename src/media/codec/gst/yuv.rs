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
        for (x, pixel) in pixels.chunks_exact_mut(4).enumerate() {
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
}
