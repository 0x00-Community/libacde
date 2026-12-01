use std::path::{Path, PathBuf};

pub struct Backlight {
    pub name: String,
    dir: PathBuf,
    max: u32,
}

impl Backlight {
    const ROOT: &str = "/sys/class/backlight";

    pub fn find() -> Option<Self> {
        Self::find_in(Path::new(Self::ROOT))
    }

    fn find_in(root: &Path) -> Option<Self> {
        let rank = |kind: &str| match kind {
            "firmware" => 0,
            "platform" => 1,
            _ => 2,
        };
        std::fs::read_dir(root)
            .ok()?
            .flatten()
            .filter_map(|entry| {
                let dir = entry.path();
                let max = read(&dir, "max_brightness")?.parse::<u32>().ok().filter(|m| *m > 0)?;
                let rank = rank(&read(&dir, "type").unwrap_or_default());
                if rank == 2 && !Self::on_screen(&dir) {
                    return None;
                }
                Some((rank, std::cmp::Reverse(max), Self { name: entry.file_name().to_string_lossy().into_owned(), dir, max }))
            })
            .min_by(|a, b| (a.0, a.1, &a.2.name).cmp(&(b.0, b.1, &b.2.name)))
            .map(|(_, _, light)| light)
    }

    fn on_screen(dir: &Path) -> bool {
        let parent = dir.join("device");
        let subsystem = std::fs::read_link(parent.join("subsystem")).ok();
        match subsystem.as_deref().and_then(Path::file_name).and_then(|name| name.to_str()) {
            Some("drm") => true,
            Some("pci") => read(&parent, "class").is_some_and(|class| class.starts_with("0x03")),
            _ => false,
        }
    }

    fn raw(&self) -> Option<u32> {
        ["actual_brightness", "brightness"].iter().find_map(|name| std::fs::read_to_string(self.dir.join(name)).ok()?.trim().parse().ok())
    }

    pub fn get(&self) -> Option<f64> {
        self.raw().map(|raw| (f64::from(raw) / f64::from(self.max)).clamp(0.0, 1.0))
    }

    pub fn set(&self, bus: &zbus::blocking::Connection, value: f64) -> Result<(), String> {
        if !value.is_finite() {
            return Err(crate::runtime::bad_request("acde.power.setBrightness: the value is 0..1"));
        }
        let lowest = self.max.div_ceil(100).max(1);
        let raw = ((value.clamp(0.0, 1.0) * f64::from(self.max)).round() as u32).clamp(lowest, self.max);
        super::bus::set_brightness(bus, &self.name, raw)
    }
}

fn read(dir: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(name)).ok().map(|text| text.trim().to_owned())
}

pub fn brightness() -> Option<f64> {
    Backlight::find()?.get()
}

pub fn set_brightness(bus: &zbus::blocking::Connection, value: f64) -> Result<(), String> {
    Backlight::find().ok_or("this computer has no backlight")?.set(bus, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(root: &Path, name: &str, subsystem: &str, class: Option<&str>) -> PathBuf {
        let dir = root.join("devices").join(name);
        std::fs::create_dir_all(&dir).expect("a device folder");
        std::fs::create_dir_all(root.join("bus").join(subsystem)).expect("a subsystem folder");
        std::os::unix::fs::symlink(root.join("bus").join(subsystem), dir.join("subsystem")).expect("the subsystem link");
        if let Some(class) = class {
            std::fs::write(dir.join("class"), class).expect("the class");
        }
        dir
    }

    fn light(root: &Path, name: &str, kind: &str, max: &str, parent: Option<&Path>) {
        let dir = root.join("backlight").join(name);
        std::fs::create_dir_all(&dir).expect("a backlight folder");
        std::fs::write(dir.join("type"), kind).expect("the type");
        std::fs::write(dir.join("max_brightness"), max).expect("the max");
        std::fs::write(dir.join("brightness"), "1").expect("the brightness");
        if let Some(parent) = parent {
            std::os::unix::fs::symlink(parent, dir.join("device")).expect("the device link");
        }
    }

    fn found(root: &Path) -> Option<String> {
        Backlight::find_in(&root.join("backlight")).map(|light| light.name)
    }

    #[test]
    fn the_screen_backlight_is_firmware_then_platform_then_a_raw_one_on_a_display() {
        let root = std::env::temp_dir().join(format!("acde-backlight-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        let touch_bar = device(&root, "0003:05AC:8102.0005", "hid", None);
        let connector = device(&root, "card1-eDP-1", "drm", None);
        let gpu = device(&root, "0000:01:00.0", "pci", Some("0x030000\n"));
        let audio = device(&root, "0000:00:1f.3", "pci", Some("0x040300\n"));
        light(&root, "appletb_backlight", "raw\n", "2\n", Some(&touch_bar));
        light(&root, "ddcci5", "raw", "100", None);
        assert_eq!(found(&root), None, "the Touch Bar's light is not the screen's");
        light(&root, "odd_backlight", "raw", "9000", Some(&audio));
        assert_eq!(found(&root), None, "nor is a light on a PCI device that is no display");
        light(&root, "nvidia_0", "raw", "100", Some(&gpu));
        assert_eq!(found(&root).as_deref(), Some("nvidia_0"));
        light(&root, "intel_backlight", "raw\n", "96000\n", Some(&connector));
        assert_eq!(found(&root).as_deref(), Some("intel_backlight"));
        light(&root, "gmux_backlight", "platform", "1023", None);
        assert_eq!(found(&root).as_deref(), Some("gmux_backlight"));
        light(&root, "acpi_video1", "firmware", "15", None);
        light(&root, "acpi_video0", "firmware", "15", None);
        light(&root, "broken", "firmware", "0", None);
        assert_eq!(found(&root).as_deref(), Some("acpi_video0"));
        _ = std::fs::remove_dir_all(root);
    }
}
