use std::collections::BTreeMap;
use std::path::Path;

const WHITE: f64 = 1.0;
const DARK_INK: f64 = 0.0124;
const FLARE: f64 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
}

pub const WHOLE: Area = Area { left: 0.0, right: 1.0, top: 0.0, bottom: 1.0 };

#[derive(Default)]
struct Mean {
    total: f64,
    count: u64,
}

impl Mean {
    fn ink(&self) -> Option<&'static str> {
        let mean = (self.count > 0).then(|| self.total / self.count as f64)?;
        let contrast = |lighter: f64, darker: f64| (lighter + FLARE) / (darker + FLARE);
        Some(if contrast(mean, DARK_INK) > contrast(WHITE, mean) { "dark" } else { "light" })
    }
}

fn span(from: f64, to: f64, size: u32) -> std::ops::Range<usize> {
    let at = |share: f64| (share * f64::from(size)).round() as usize;
    at(from)..at(to).max(at(from) + 1).min(size as usize)
}

fn linear(channel: u8) -> f64 {
    let c = f64::from(channel) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn luminance([r, g, b]: [u8; 3]) -> f64 {
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

pub fn inks<'a>(path: &Path, areas: &[(&'a str, Area)]) -> Option<BTreeMap<&'a str, &'static str>> {
    let reader = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    if !matches!(reader.format(), Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)) {
        return None;
    }
    let picture = reader.decode().ok()?.into_rgb8();
    let (width, height) = picture.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let ink = |area: &Area| {
        let mut mean = Mean::default();
        for y in span(area.top, area.bottom, height) {
            for x in span(area.left, area.right, width) {
                mean.total += luminance(picture.get_pixel(x as u32, y as u32).0);
                mean.count += 1;
            }
        }
        mean.ink()
    };
    areas.iter().map(|(name, area)| Some((*name, ink(area)?))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: Area = Area { left: 0.0, right: 0.5, top: 0.0, bottom: 1.0 };
    const RIGHT: Area = Area { left: 0.5, right: 1.0, top: 0.0, bottom: 1.0 };

    fn picture(name: &str, format: image::ImageFormat, grey: impl Fn(u32) -> u8) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("acde-ink-{}-{name}", std::process::id()));
        let pixels = image::RgbImage::from_fn(16, 10, |x, _| image::Rgb([grey(x); 3]));
        pixels.save_with_format(&path, format).expect("a picture");
        path
    }

    #[test]
    fn a_bright_area_takes_dark_ink_and_a_dark_area_light_ink_in_png_and_jpeg() {
        for (name, format) in [("halves.png", image::ImageFormat::Png), ("halves.jpg", image::ImageFormat::Jpeg)] {
            let path = picture(name, format, |x| if x < 8 { 245 } else { 20 });
            let read = inks(&path, &[("whole", WHOLE), ("left", LEFT), ("right", RIGHT)]).expect("readable");
            assert_eq!((read["left"], read["right"]), ("dark", "light"), "{name}");
            std::fs::remove_file(path).expect("removed");
        }
    }

    #[test]
    fn a_file_that_is_not_a_png_or_jpeg_reads_as_nothing() {
        let path = std::env::temp_dir().join(format!("acde-ink-{}-not.png", std::process::id()));
        std::fs::write(&path, b"not a picture").expect("written");
        assert_eq!(inks(&path, &[("whole", WHOLE)]), None);
        assert_eq!(inks(Path::new("/nonexistent/acde-ink.png"), &[("whole", WHOLE)]), None);
        std::fs::remove_file(path).expect("removed");
    }
}
