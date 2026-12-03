use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Storage {
    #[default]
    Default,
    Memory,
    Dir(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub dev: Option<String>,
    pub debug_dir: Option<PathBuf>,
    pub managed: bool,
    pub package_dirs: Vec<PathBuf>,
    pub storage: Storage,
    pub places: Option<PathBuf>,
    pub color_scheme: Option<String>,
    pub backend_runtime: Option<String>,
    pub inspect_backend: Option<String>,
    pub null_audio: bool,
    pub fake_capture: bool,
    pub frame_style: Option<String>,
    pub paint_verify: bool,
    pub canvas_max_commands: Option<usize>,
    pub web_fps: Option<f64>,
    pub profile_dir: Option<PathBuf>,
    pub profile_seconds: Option<u64>,
    pub code_cache: bool,
    pub code_cache_dir: Option<PathBuf>,
    pub gpu_cache_dir: Option<PathBuf>,
    pub gpu_allow_cpu: bool,
    pub js_dir: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dev: None,
            debug_dir: None,
            managed: false,
            package_dirs: Vec::new(),
            storage: Storage::Default,
            places: None,
            color_scheme: None,
            backend_runtime: None,
            inspect_backend: None,
            null_audio: false,
            fake_capture: false,
            frame_style: None,
            paint_verify: false,
            canvas_max_commands: None,
            web_fps: None,
            profile_dir: None,
            profile_seconds: None,
            code_cache: true,
            code_cache_dir: None,
            gpu_cache_dir: None,
            gpu_allow_cpu: false,
            js_dir: None,
        }
    }
}

impl Settings {
    pub fn from_env() -> Self {
        Self::from_vars(|name| std::env::var_os(name))
    }

    pub fn from_vars(var: impl Fn(&str) -> Option<OsString>) -> Self {
        let text = |name: &str| var(name).and_then(|value| value.into_string().ok());
        let set = |name: &str| text(name).filter(|value| !value.is_empty());
        let path = |name: &str| var(name).filter(|value| !value.is_empty()).map(PathBuf::from);
        let storage = match var("ACDE_STORAGE") {
            None => Storage::Default,
            Some(dir) if dir.is_empty() => Storage::Memory,
            Some(dir) => Storage::Dir(PathBuf::from(dir)),
        };
        Self {
            dev: text("ACDE_DEV"),
            debug_dir: path("ACDE_DEBUG_DIR"),
            managed: var("ACDE_MANAGER_FD").is_some(),
            package_dirs: var("ACDE_PATH").map(|list| std::env::split_paths(&list).filter(|dir| !dir.as_os_str().is_empty()).collect()).unwrap_or_default(),
            storage,
            places: path("ACDE_PLACES"),
            color_scheme: set("ACDE_COLOR_SCHEME"),
            backend_runtime: set("ACDE_RUNTIME"),
            inspect_backend: text("ACDE_INSPECT_BACKEND"),
            null_audio: text("ACDE_AUDIO").is_some_and(|value| value == "null"),
            fake_capture: text("ACDE_CAPTURE").is_some_and(|value| value == "fake"),
            frame_style: set("ACDE_FRAME_STYLE"),
            paint_verify: text("ACDE_PAINT_VERIFY").is_some_and(|value| value == "1"),
            canvas_max_commands: text("ACDE_CANVAS_MAX_COMMANDS").and_then(|value| value.parse().ok()),
            web_fps: text("ACDE_WEB_FPS").and_then(|value| value.parse().ok()).filter(|fps: &f64| *fps > 0.0),
            profile_dir: var("ACDE_PROFILE_DIR").map(PathBuf::from),
            profile_seconds: text("ACDE_PROFILE_SECONDS").and_then(|value| value.parse().ok()).filter(|seconds: &u64| *seconds > 0),
            code_cache: !text("ACDE_CODE_CACHE").is_some_and(|value| value == "off" || value == "0"),
            code_cache_dir: var("ACDE_CODE_CACHE_DIR").map(PathBuf::from).filter(|dir| dir.is_absolute()),
            gpu_cache_dir: var(crate::gpu::cache::DIR_VAR).map(PathBuf::from).filter(|dir| dir.is_absolute()),
            gpu_allow_cpu: text(crate::gpu::ALLOW_CPU).is_some_and(|value| value == "1"),
            js_dir: var("ACDEV_JS_DIR").map(PathBuf::from),
        }
    }

    pub fn dev_mode(&self) -> bool {
        self.dev.is_some()
    }
}

static GIVEN: OnceLock<Settings> = OnceLock::new();
static FROM_ENV: AtomicBool = AtomicBool::new(false);

#[derive(Debug, PartialEq)]
pub enum Refused {
    AlreadyGiven,
    AlreadyRead,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refused::AlreadyGiven => "the runtime settings were given already",
            Refused::AlreadyRead => "the runtime settings were read from the environment before the front end gave its own",
        })
    }
}

impl std::error::Error for Refused {}

pub fn give(settings: Settings) -> Result<(), Refused> {
    if FROM_ENV.load(Ordering::SeqCst) {
        return Err(Refused::AlreadyRead);
    }
    GIVEN.set(settings).map_err(|_| Refused::AlreadyGiven)?;
    if FROM_ENV.load(Ordering::SeqCst) {
        return Err(Refused::AlreadyRead);
    }
    Ok(())
}

pub fn given() -> Option<&'static Settings> {
    GIVEN.get()
}

pub fn with<T>(read: impl FnOnce(&Settings) -> T) -> T {
    match GIVEN.get() {
        Some(settings) => read(settings),
        None => {
            FROM_ENV.store(true, Ordering::SeqCst);
            read(&Settings::from_env())
        }
    }
}

pub fn ours(name: &str) -> bool {
    name.starts_with("ACDE_") || name.starts_with("ACDEV_")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
        move |name| pairs.iter().find(|(key, _)| *key == name).map(|(_, value)| OsString::from(value))
    }

    #[test]
    fn an_empty_environment_gives_the_defaults() {
        assert_eq!(Settings::from_vars(vars(&[])), Settings::default());
    }

    #[cfg(not(windows))]
    const PATH: &str = "/a::/b";
    #[cfg(windows)]
    const PATH: &str = "C:\\a;;C:\\b";

    #[test]
    fn the_environment_reads_as_it_always_did() {
        let given = Settings::from_vars(vars(&[
            ("ACDE_DEV", "/tmp/dev.sock"),
            ("ACDE_PATH", PATH),
            ("ACDE_STORAGE", ""),
            ("ACDE_AUDIO", "null"),
            ("ACDE_CAPTURE", "fake"),
            ("ACDE_PAINT_VERIFY", "1"),
            ("ACDE_WEB_FPS", "-3"),
            ("ACDE_CODE_CACHE", "off"),
            ("ACDE_GPU_CACHE_DIR", "relative"),
            ("ACDE_GPU_ALLOW_CPU", "1"),
            ("ACDE_MANAGER_FD", "3"),
        ]));
        assert_eq!(given.dev.as_deref(), Some("/tmp/dev.sock"));
        assert_eq!(given.package_dirs.len(), 2);
        assert_eq!(given.storage, Storage::Memory);
        assert!(given.null_audio && given.fake_capture && given.paint_verify && given.gpu_allow_cpu && given.managed);
        assert_eq!(given.web_fps, None);
        assert!(!given.code_cache);
        assert_eq!(given.gpu_cache_dir, None);
        assert_eq!(Settings::from_vars(vars(&[("ACDE_STORAGE", "/s")])).storage, Storage::Dir("/s".into()));
    }

    #[test]
    fn our_variables_are_told_apart() {
        assert!(ours("ACDE_PATH") && ours("ACDEV_JS_DIR"));
        assert!(!ours("XDG_DATA_HOME") && !ours("ACDEFOO"));
    }
}
