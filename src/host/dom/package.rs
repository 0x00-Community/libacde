use std::cell::RefCell;

use url::Url;

use crate::host::realm::realm_local;
use crate::render::Resource;
use crate::runtime::{FetchFound as Found, FetchServed as Served};

const TYPES: [(&str, &str); 27] = [
    ("html", "text/html"),
    ("htm", "text/html"),
    ("js", "text/javascript"),
    ("mjs", "text/javascript"),
    ("css", "text/css"),
    ("json", "application/json"),
    ("wasm", "application/wasm"),
    ("woff", "font/woff"),
    ("woff2", "font/woff2"),
    ("ttf", "font/ttf"),
    ("otf", "font/otf"),
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("svg", "image/svg+xml"),
    ("avif", "image/avif"),
    ("bmp", "image/bmp"),
    ("ico", "image/x-icon"),
    ("mp3", "audio/mpeg"),
    ("wav", "audio/wav"),
    ("ogg", "audio/ogg"),
    ("flac", "audio/flac"),
    ("m4a", "audio/mp4"),
    ("mp4", "video/mp4"),
    ("webm", "video/webm"),
];

realm_local! {
    static PACKAGE: RefCell<Vec<Resource>> = RefCell::default();
}

pub fn package() -> Vec<Resource> {
    PACKAGE.with(|p| p.borrow().clone())
}

pub fn adopt_package(roots: Vec<Resource>) {
    PACKAGE.with(|p| *p.borrow_mut() = roots);
}

pub(crate) fn type_of(path: &str) -> &'static str {
    if path.ends_with('/') {
        return "text/html";
    }
    let name = path.rsplit('/').next().unwrap_or_default();
    let extension = name.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).unwrap_or_default();
    TYPES.iter().find(|(known, _)| *known == extension).map_or("application/octet-stream", |(_, kind)| kind)
}

pub(crate) fn found(roots: &[Resource], url: &Url, allowed: super::Allowance) -> Found {
    let assets = super::Assets::new(roots.to_vec());
    let read = |url: &Url| assets.read(url.as_str(), allowed);
    let mut url = url.clone();
    url.set_fragment(None);
    if let Some(body) = read(&url) {
        return Found::File { body, kind: type_of(url.path()).to_owned() };
    }
    if url.path().ends_with('/') {
        return Found::Missing;
    }
    let mut folder = url.clone();
    folder.set_path(&format!("{}/", url.path()));
    if read(&folder).is_some() { Found::Moved(folder) } else { Found::Missing }
}

pub(crate) fn served(roots: Vec<Resource>, allowed: super::Allowance) -> Option<Served> {
    (!roots.is_empty()).then(|| Served::new(super::ORIGIN, move |url| found(&roots, url, allowed)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: super::super::Allowance = super::super::Allowance { system: true, most: crate::render::MAX_READ };

    #[test]
    fn the_package_types_are_the_pages_own() {
        let script = include_str!("../../../js/dom/src/core/net/index.ts");
        let table = script.split("const TYPES: Record<string, string> = {").nth(1).and_then(|rest| rest.split('}').next()).expect("the page's TYPES");
        let pairs: Vec<(String, String)> = table
            .split(',')
            .filter_map(|pair| pair.split_once(':'))
            .map(|(name, kind)| (name.trim().to_owned(), kind.trim().trim_matches('\'').to_owned()))
            .collect();
        assert_eq!(pairs.len(), TYPES.len(), "{pairs:?}");
        for (name, kind) in &pairs {
            assert_eq!(type_of(&format!("/a/b.{name}")), kind, "{name}");
            assert_eq!(type_of(&format!("/a/B.{}", name.to_ascii_uppercase())), kind, "{name}");
        }
        assert_eq!(type_of("/a/"), "text/html");
        assert_eq!(type_of("/a/b"), "application/octet-stream");
        assert_eq!(type_of("/a.b/c"), "application/octet-stream");
    }

    #[test]
    fn a_package_url_is_a_file_a_folder_to_move_to_or_missing() {
        let root = std::path::PathBuf::from(format!("/tmp/j8probe/or/package-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("app/sub")).unwrap();
        std::fs::write(root.join("app/a.js"), "a()").unwrap();
        std::fs::write(root.join("app/sub/index.html"), "<p>sub</p>").unwrap();
        std::fs::write(root.join("secret.txt"), "J8PROBE").unwrap();
        let roots = vec![Resource { prefix: "/".into(), dirs: vec![format!("{}/app/", root.display())] }];
        let at = |path: &str| found(&roots, &Url::parse(&format!("http://acde.local{path}")).unwrap(), ALL);
        assert!(matches!(at("/a.js#x"), Found::File { body, kind } if body == b"a()" && kind == "text/javascript"));
        assert!(matches!(at("/sub/"), Found::File { body, kind } if body == b"<p>sub</p>" && kind == "text/html"));
        assert!(matches!(at("/sub?q=1"), Found::Moved(to) if to.as_str() == "http://acde.local/sub/?q=1"));
        for path in ["/missing.js", "/%2e%2e/secret.txt", "/../secret.txt", "/nothing/"] {
            assert!(matches!(at(path), Found::Missing), "{path}");
        }
        assert!(matches!(found(&roots, &Url::parse("https://acde.local/a.js").unwrap(), ALL), Found::Missing), "another origin");
        assert!(served(Vec::new(), ALL).is_none(), "no roots, nothing served");
        _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_source_map_is_never_an_asset_however_its_name_is_written() {
        let root = std::path::PathBuf::from(format!("/tmp/j8probe/or/package-map-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.js"), "a()").unwrap();
        std::fs::write(root.join("a.js.map"), "J8PROBE-MAP").unwrap();
        let roots = vec![Resource { prefix: "/".into(), dirs: vec![format!("{}/", root.display())] }];
        let at = |path: &str| found(&roots, &Url::parse(&format!("http://acde.local{path}")).unwrap(), ALL);
        assert!(matches!(at("/a.js"), Found::File { .. }));
        for path in ["/a.js.map", "/a.js%2emap", "/a.js%2Emap", "/a%2ejs%2emap", "/a.js.%6dap"] {
            assert!(matches!(at(path), Found::Missing), "{path}");
        }
        let assets = super::super::Assets::new(roots.clone());
        assert!(assets.file("http://acde.local/a.js%2emap", true, false).is_some(), "a source map is read as one");
        assert!(assets.file("http://acde.local/a.js", true, false).is_none(), "a script is not a source map");
        _ = std::fs::remove_dir_all(&root);
    }
}
