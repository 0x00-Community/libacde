use std::path::Path;

const ZONEINFO: &str = "zoneinfo/";
const LOCALTIME: &str = "/etc/localtime";
const TIMEZONE: &str = "/etc/timezone";
const UTC: &str = "UTC";

pub fn local_zone() -> String {
    zone(std::env::var("TZ").ok().as_deref(), Path::new(LOCALTIME), Path::new(TIMEZONE))
}

#[cfg(target_os = "linux")]
pub fn system_zone() -> Option<String> {
    configured(Path::new(LOCALTIME), Path::new(TIMEZONE))
}

pub fn zone_of(target: &str) -> Option<String> {
    target.rsplit_once(ZONEINFO).map(|(_, zone)| zone.to_owned()).filter(|zone| !zone.is_empty())
}

pub fn linked(path: &Path) -> Option<String> {
    zone_of(&std::fs::read_link(path).ok()?.to_string_lossy())
}

fn zone(tz: Option<&str>, localtime: &Path, timezone: &Path) -> String {
    tz.and_then(given).or_else(|| configured(localtime, timezone)).unwrap_or_else(|| UTC.to_owned())
}

fn given(tz: &str) -> Option<String> {
    let tz = tz.trim().trim_start_matches(':');
    if tz.is_empty() {
        return None;
    }
    if let Some(zone) = zone_of(tz) {
        return Some(zone);
    }
    if tz.starts_with('/') {
        return linked(Path::new(tz));
    }
    Some(tz.to_owned())
}

fn configured(localtime: &Path, timezone: &Path) -> Option<String> {
    linked(localtime).or_else(|| std::fs::read_to_string(timezone).ok().map(|text| text.trim().to_owned()).filter(|zone| !zone.is_empty()))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    struct Etc(std::path::PathBuf);

    impl Etc {
        fn new(name: &str) -> Etc {
            let dir = std::env::temp_dir().join(format!("acde-zone-{name}-{}", std::process::id()));
            _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Etc(dir)
        }

        fn localtime(&self, target: &str) -> &Etc {
            std::os::unix::fs::symlink(target, self.0.join("localtime")).unwrap();
            self
        }

        fn timezone(&self, text: &str) -> &Etc {
            std::fs::write(self.0.join("timezone"), text).unwrap();
            self
        }

        fn zone(&self, tz: Option<&str>) -> String {
            zone(tz, &self.0.join("localtime"), &self.0.join("timezone"))
        }
    }

    impl Drop for Etc {
        fn drop(&mut self) {
            _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn tz_names_a_zone_with_or_without_its_colon_and_zoneinfo_path() {
        let etc = Etc::new("tz");
        etc.localtime("/usr/share/zoneinfo/America/New_York");
        assert_eq!(etc.zone(Some("Asia/Shanghai")), "Asia/Shanghai");
        assert_eq!(etc.zone(Some(":Asia/Shanghai")), "Asia/Shanghai");
        assert_eq!(etc.zone(Some("/usr/share/zoneinfo/Asia/Shanghai")), "Asia/Shanghai");
        assert_eq!(etc.zone(Some(":/usr/share/zoneinfo/Europe/Berlin")), "Europe/Berlin");
        assert_eq!(etc.zone(Some("UTC")), "UTC");
    }

    #[test]
    fn tz_that_is_a_path_follows_its_link() {
        let etc = Etc::new("path");
        etc.localtime("/var/db/timezone/zoneinfo/Asia/Tokyo");
        let link = etc.0.join("localtime").to_string_lossy().into_owned();
        assert_eq!(etc.zone(Some(&format!(":{link}"))), "Asia/Tokyo");
        assert_eq!(etc.zone(Some(&link)), "Asia/Tokyo");
    }

    #[test]
    fn without_tz_the_localtime_link_names_the_zone() {
        let etc = Etc::new("link");
        etc.localtime("../usr/share/zoneinfo/Asia/Shanghai").timezone("Europe/Paris\n");
        assert_eq!(etc.zone(None), "Asia/Shanghai");
        assert_eq!(etc.zone(Some("")), "Asia/Shanghai");
        assert_eq!(etc.zone(Some(":")), "Asia/Shanghai");
    }

    #[test]
    fn a_nixos_localtime_link_names_the_zone() {
        let etc = Etc::new("nixos");
        etc.localtime("/etc/zoneinfo/Asia/Shanghai");
        assert_eq!(etc.zone(None), "Asia/Shanghai");
        let etc = Etc::new("store");
        etc.localtime("/nix/store/0123456789abcdfghijklmnpqrsvwxyz-tzdata-2025b/share/zoneinfo/America/Sao_Paulo");
        assert_eq!(etc.zone(None), "America/Sao_Paulo");
    }

    #[test]
    fn without_a_link_etc_timezone_names_the_zone() {
        let etc = Etc::new("file");
        etc.timezone("Europe/Paris\n");
        assert_eq!(etc.zone(None), "Europe/Paris");
        let etc = Etc::new("copy");
        std::fs::write(etc.0.join("localtime"), b"TZif").unwrap();
        etc.timezone("Asia/Kolkata");
        assert_eq!(etc.zone(None), "Asia/Kolkata");
    }

    #[test]
    fn with_nothing_to_go_by_the_zone_is_utc() {
        let etc = Etc::new("none");
        assert_eq!(etc.zone(None), "UTC");
        etc.timezone("  \n");
        assert_eq!(etc.zone(None), "UTC");
        etc.localtime("/somewhere/else");
        assert_eq!(etc.zone(None), "UTC");
    }

    #[test]
    fn zone_of_takes_what_follows_the_last_zoneinfo() {
        assert_eq!(zone_of("/var/db/timezone/zoneinfo/Asia/Singapore").as_deref(), Some("Asia/Singapore"));
        assert_eq!(zone_of("/usr/share/zoneinfo/"), None);
        assert_eq!(zone_of("/etc/localtime"), None);
    }
}
