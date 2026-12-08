use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

pub(crate) const FOLLOW_EVERY: Duration = Duration::from_secs(1);

const ZONEINFO: &str = "zoneinfo/";
const LOCALTIME: &str = "/etc/localtime";
const TIMEZONE: &str = "/etc/timezone";
const UTC: &str = "UTC";

pub fn local_zone() -> String {
    zone(std::env::var("TZ").ok().as_deref(), Path::new(LOCALTIME), Path::new(TIMEZONE))
}

pub(crate) struct LocalZone {
    read: Box<dyn Fn() -> String + Send + Sync>,
    every: Duration,
    last: Mutex<(Instant, String)>,
}

impl LocalZone {
    pub(crate) fn new() -> LocalZone {
        LocalZone::reading(local_zone, FOLLOW_EVERY)
    }

    pub(crate) fn reading(read: impl Fn() -> String + Send + Sync + 'static, every: Duration) -> LocalZone {
        let zone = read();
        LocalZone { read: Box::new(read), every, last: Mutex::new((Instant::now(), zone)) }
    }

    pub(crate) fn get(&self) -> String {
        let now = Instant::now();
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        if now.saturating_duration_since(last.0) >= self.every {
            *last = (now, (self.read)());
        }
        last.1.clone()
    }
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
    fn a_local_zone_reads_again_once_a_period_is_up_and_not_before() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let reads = Arc::new(AtomicUsize::new(0));
        let current = Arc::new(Mutex::new("Asia/Shanghai".to_owned()));
        let source = |reads: &Arc<AtomicUsize>, current: &Arc<Mutex<String>>| {
            let (reads, current) = (reads.clone(), current.clone());
            move || {
                reads.fetch_add(1, Ordering::Relaxed);
                current.lock().unwrap().clone()
            }
        };
        let held = LocalZone::reading(source(&reads, &current), Duration::from_secs(3600));
        *current.lock().unwrap() = "America/New_York".to_owned();
        assert!((0..10_000).all(|_| held.get() == "Asia/Shanghai"));
        assert_eq!(reads.load(Ordering::Relaxed), 1);
        reads.store(0, Ordering::Relaxed);
        let period = Duration::from_millis(20);
        let followed = LocalZone::reading(source(&reads, &current), period);
        *current.lock().unwrap() = "Europe/Berlin".to_owned();
        std::thread::sleep(period);
        assert_eq!(followed.get(), "Europe/Berlin");
        assert_eq!(reads.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_local_zone_follows_a_new_localtime_link() {
        let etc = Etc::new("follow");
        etc.localtime("/usr/share/zoneinfo/Asia/Shanghai");
        let (localtime, timezone) = (etc.0.join("localtime"), etc.0.join("timezone"));
        let period = Duration::from_millis(20);
        let followed = LocalZone::reading(move || zone(None, &localtime, &timezone), period);
        assert_eq!(followed.get(), "Asia/Shanghai");
        std::fs::remove_file(etc.0.join("localtime")).unwrap();
        etc.localtime("/usr/share/zoneinfo/America/New_York");
        std::thread::sleep(period);
        assert_eq!(followed.get(), "America/New_York");
    }

    #[test]
    fn zone_of_takes_what_follows_the_last_zoneinfo() {
        assert_eq!(zone_of("/var/db/timezone/zoneinfo/Asia/Singapore").as_deref(), Some("Asia/Singapore"));
        assert_eq!(zone_of("/usr/share/zoneinfo/"), None);
        assert_eq!(zone_of("/etc/localtime"), None);
    }
}
