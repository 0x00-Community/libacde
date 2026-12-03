use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub const DIR_VAR: &str = "ACDE_GPU_CACHE_DIR";
pub const MESA_VAR: &str = "MESA_SHADER_CACHE_DIR";

pub fn dir() -> Option<PathBuf> {
    dir_from(crate::settings::with(|settings| settings.gpu_cache_dir.clone()), |name| std::env::var_os(name))
}

pub fn environment(dir: &Path) -> [(&'static str, PathBuf); 2] {
    [(DIR_VAR, dir.to_path_buf()), (MESA_VAR, dir.join("mesa"))]
}

fn dir_from(given: Option<PathBuf>, var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let absolute = |name: &str| var(name).map(PathBuf::from).filter(|p| p.is_absolute());
    given
        .filter(|dir| dir.is_absolute())
        .or_else(|| Some(absolute("XDG_CACHE_HOME").or_else(|| Some(absolute("HOME")?.join(".cache")))?.join("acde").join("gpu")))
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn pipelines(dir: &Path) -> PathBuf {
    dir.join("wgpu").join(env!("CARGO_PKG_VERSION"))
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn drop_other_versions(pipelines: &Path) {
    let (Some(all), Some(mine)) = (pipelines.parent(), pipelines.file_name()) else { return };
    let Ok(entries) = std::fs::read_dir(all) else { return };
    for entry in entries.flatten().filter(|e| e.file_name() != mine) {
        let path = entry.path();
        let removed = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        if let Err(e) = removed {
            log::debug!("wgpu pipeline cache: {} of another version stays: {e}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(given: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let given: Vec<(String, String)> = given.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |name| given.iter().find(|(k, _)| k == name).map(|(_, v)| OsString::from(v))
    }

    fn from(given: &[(&str, &str)]) -> Option<PathBuf> {
        dir_from(crate::settings::Settings::from_vars(vars(given)).gpu_cache_dir, vars(given))
    }

    #[test]
    fn the_launcher_gives_the_folder_else_the_users_cache() {
        let all = [(DIR_VAR, "/run/acde/gpu"), ("XDG_CACHE_HOME", "/home/a/.c"), ("HOME", "/home/a")];
        assert_eq!(from(&all), Some("/run/acde/gpu".into()));
        assert_eq!(from(&[(DIR_VAR, "relative"), ("XDG_CACHE_HOME", "/home/a/.c")]), Some("/home/a/.c/acde/gpu".into()));
        assert_eq!(from(&[("HOME", "/home/a")]), Some("/home/a/.cache/acde/gpu".into()));
        assert_eq!(from(&[]), None);
    }

    #[test]
    fn the_environment_points_wgpu_and_mesa_into_the_folder() {
        let [(dir_var, dir), (mesa_var, mesa)] = environment(Path::new("/run/acde/gpu"));
        assert_eq!((dir_var, dir), (DIR_VAR, PathBuf::from("/run/acde/gpu")));
        assert_eq!((mesa_var, mesa), (MESA_VAR, PathBuf::from("/run/acde/gpu/mesa")));
    }

    #[test]
    fn pipelines_are_kept_per_version_and_other_versions_go() {
        let root = std::env::temp_dir().join(format!("acde-gpu-cache-{}", std::process::id()));
        let mine = pipelines(&root);
        assert_eq!(mine, root.join("wgpu").join(env!("CARGO_PKG_VERSION")));
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::write(mine.join("key"), b"new").unwrap();
        std::fs::create_dir_all(root.join("wgpu").join("0.0.1")).unwrap();
        std::fs::write(root.join("wgpu").join("unversioned-key"), b"old").unwrap();
        drop_other_versions(&mine);
        let left: Vec<_> = std::fs::read_dir(root.join("wgpu")).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, [OsString::from(env!("CARGO_PKG_VERSION"))]);
        assert!(mine.join("key").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
