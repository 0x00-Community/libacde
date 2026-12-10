use std::path::{Component, Path, PathBuf};

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resource {
    pub prefix: String,
    pub dirs: Vec<PathBuf>,
}

pub fn resources(package: &Path, assets: Option<&Value>) -> Vec<Resource> {
    let root = package.canonicalize().ok();
    let mut listed: Vec<Resource> = assets
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(prefix, _)| valid_prefix(prefix))
        .filter_map(|(prefix, dirs)| {
            let dirs = dirs.as_array()?.iter().filter_map(Value::as_str).filter_map(|dir| inside(package, root.as_deref(), dir)).collect();
            Some(Resource { prefix: prefix.clone(), dirs })
        })
        .collect();
    if !listed.iter().any(|r| r.prefix == "/") {
        listed.push(Resource { prefix: "/".into(), dirs: vec![package.to_path_buf()] });
    }
    listed
}

fn valid_prefix(prefix: &str) -> bool {
    let Some(rest) = prefix.strip_prefix('/') else { return false };
    if rest.is_empty() {
        return true;
    }
    let Some(inner) = rest.strip_suffix('/') else { return false };
    inner.split('/').all(|segment| {
        !segment.is_empty() && segment != "." && segment != ".." && segment.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    })
}

fn inside(package: &Path, root: Option<&Path>, dir: &str) -> Option<PathBuf> {
    let drive = dir.as_bytes().get(1) == Some(&b':') && dir.as_bytes()[0].is_ascii_alphabetic();
    if dir.contains('\0') || dir.starts_with('/') || dir.starts_with('\\') || drive || Path::new(dir).is_absolute() {
        return None;
    }
    let mut relative = PathBuf::new();
    for part in Path::new(&dir.replace('\\', "/")).components() {
        match part {
            Component::Normal(name) => relative.push(name),
            Component::ParentDir if relative.pop() => {}
            Component::CurDir => {}
            _ => return None,
        }
    }
    let joined = package.join(relative);
    match (root, joined.canonicalize()) {
        (Some(root), Ok(real)) if !real.starts_with(root) => None,
        _ => Some(joined),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn place(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("acde-wire-assets-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pkg/dist/web")).unwrap();
        std::fs::create_dir_all(dir.join("other")).unwrap();
        dir
    }

    #[test]
    fn folders_outside_the_package_are_dropped() {
        let dir = place("outside");
        let pkg = dir.join("pkg");
        let assets = json!({
            "/": ["dist/web", "public assets", "../other", "/outside", "C:/x", "a/../../other", "dist/./web/"],
            "/app/.webpack/": ["dist/.webpack"],
            "//": ["dist"],
            "/app/../": ["dist"],
            "/x": ["dist"],
            "/bad prefix/": ["dist"],
            "/none/": "dist",
        });
        let got = resources(&pkg, Some(&assets));
        assert_eq!(
            got,
            vec![
                Resource { prefix: "/".into(), dirs: vec![pkg.join("dist/web"), pkg.join("public assets"), pkg.join("dist/web")] },
                Resource { prefix: "/app/.webpack/".into(), dirs: vec![pkg.join("dist/.webpack")] },
            ]
        );
        assert_eq!(resources(&pkg, Some(&json!({ "/": ["../other"] }))), vec![Resource { prefix: "/".into(), dirs: vec![] }]);
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_a_root_mapping_the_package_serves_slash() {
        let dir = place("root");
        let pkg = dir.join("pkg");
        let got = resources(&pkg, Some(&json!({ "/media/": ["dist"] })));
        assert_eq!(got.last(), Some(&Resource { prefix: "/".into(), dirs: vec![pkg.clone()] }));
        assert_eq!(resources(&pkg, None), vec![Resource { prefix: "/".into(), dirs: vec![pkg.clone()] }]);
        _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_package_is_dropped_and_one_inside_is_kept() {
        let dir = place("link");
        let pkg = dir.join("pkg");
        std::os::unix::fs::symlink(dir.join("other"), pkg.join("out")).unwrap();
        std::os::unix::fs::symlink(pkg.join("dist"), pkg.join("in")).unwrap();
        let got = resources(&pkg, Some(&json!({ "/": ["out", "in"] })));
        assert_eq!(got, vec![Resource { prefix: "/".into(), dirs: vec![pkg.join("in")] }]);
        _ = std::fs::remove_dir_all(&dir);
    }
}
