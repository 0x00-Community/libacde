use std::path::PathBuf;

use crate::host::schemes::AppScheme;

#[derive(Clone, Debug, Default)]
pub(crate) struct Entitled {
    pub resources: Vec<crate::render::Resource>,
    pub package: Vec<crate::render::Resource>,
    pub page: Option<PathBuf>,
    pub schemes: Vec<AppScheme>,
    pub serves_schemes: bool,
}

#[derive(serde::Deserialize)]
struct GivenResource {
    prefix: String,
    #[serde(default)]
    dirs: Vec<String>,
}

fn resources_of(init: &serde_json::Value) -> Vec<crate::render::Resource> {
    let given = init.get("resources").cloned().map(serde_json::from_value::<Vec<GivenResource>>);
    match given {
        Some(Ok(given)) => given.into_iter().map(|r| crate::render::Resource { prefix: r.prefix, dirs: r.dirs }).collect(),
        Some(Err(e)) => {
            log::warn!("j8: the launcher's resources are not a list of {{prefix, dirs}}: {e}");
            Vec::new()
        }
        None => Vec::new(),
    }
}

fn schemes_of(init: &serde_json::Value) -> Vec<AppScheme> {
    let Some(list) = init.get("schemes").and_then(serde_json::Value::as_array) else { return Vec::new() };
    list.iter()
        .filter_map(|pair| {
            let name = pair.get(0)?.as_str()?.to_ascii_lowercase();
            Some(AppScheme { name, standard: pair.get(1).and_then(serde_json::Value::as_bool).unwrap_or(false) })
        })
        .collect()
}

impl Entitled {
    pub(crate) fn launched(init: &serde_json::Value) -> Self {
        if !crate::host::origin::is_apps_window(init) {
            return Self::default();
        }
        let kind = init.get("kind").and_then(serde_json::Value::as_str);
        let window = kind == Some("window");
        let page = (kind == Some("desktop")).then(|| init.get("page").and_then(serde_json::Value::as_str).map(PathBuf::from)).flatten();
        let app = init.get("app").is_some_and(serde_json::Value::is_object);
        let resources = resources_of(init);
        Self { package: resources.clone(), resources, page, schemes: if window { schemes_of(init) } else { Vec::new() }, serves_schemes: window && app }
    }

    pub(crate) fn prefixes(&self) -> serde_json::Value {
        self.resources.iter().map(|r| serde_json::json!({ "prefix": r.prefix, "dirs": [] })).collect()
    }

    pub(crate) fn shown(&self, mut init: serde_json::Value) -> String {
        if let Some(fields) = init.as_object_mut() {
            fields.remove("page");
            fields.insert("resources".into(), self.prefixes());
        }
        init.to_string()
    }

    pub(crate) fn frame(origin: &crate::host::origin::Origin, from_app: bool, package: Vec<crate::render::Resource>) -> Self {
        let own = *origin == crate::host::origin::Origin::home();
        let package = if from_app || own { package } else { Vec::new() };
        Self { resources: if own { package.clone() } else { Vec::new() }, package, ..Self::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::Entitled;
    use crate::host::origin::Origin;

    fn resources(entitled: &Entitled) -> Vec<(String, Vec<String>)> {
        entitled.resources.iter().map(|r| (r.prefix.clone(), r.dirs.clone())).collect()
    }

    #[test]
    fn a_launched_page_takes_its_roots_page_and_schemes_from_the_launcher_init() {
        let init = serde_json::json!({
            "kind": "window", "app": { "id": "x" },
            "resources": [{ "prefix": "/", "dirs": ["/apps/x/"] }, { "prefix": "/media/", "dirs": ["/lent/"] }],
            "schemes": [["APP", true], ["plain", false], [1, true]],
            "page": "/etc/passwd",
        });
        let entitled = Entitled::launched(&init);
        assert_eq!(resources(&entitled), vec![("/".into(), vec!["/apps/x/".into()]), ("/media/".into(), vec!["/lent/".into()])]);
        assert_eq!(entitled.package.len(), 2, "the launcher's roots are the app's package");
        assert_eq!(entitled.page, None, "only a desktop has a page file");
        assert_eq!(entitled.schemes.iter().map(|s| (s.name.as_str(), s.standard)).collect::<Vec<_>>(), vec![("app", true), ("plain", false)]);
        assert!(entitled.serves_schemes);
        let desktop = Entitled::launched(&serde_json::json!({ "kind": "desktop", "page": "/d/index.html", "schemes": [["app", true]] }));
        assert_eq!(desktop.page.as_deref(), Some(std::path::Path::new("/d/index.html")));
        assert!(desktop.schemes.is_empty() && !desktop.serves_schemes, "a desktop serves no app schemes");
        assert!(Entitled::launched(&serde_json::json!({ "kind": "window", "resources": "/" })).resources.is_empty());
    }

    #[test]
    fn a_window_the_launcher_points_at_a_url_the_app_does_not_serve_gets_none_of_the_apps_roots() {
        let at = |url: &str, schemes: serde_json::Value| {
            Entitled::launched(&serde_json::json!({
                "kind": "window", "app": { "id": "x" }, "url": url, "schemes": schemes,
                "resources": [{ "prefix": "/", "dirs": ["/apps/x/"] }],
            }))
        };
        for (url, schemes) in [
            ("http://127.0.0.1:59836/", serde_json::json!([["http", true]])),
            ("https://bank.example/", serde_json::json!([["https", true], ["app", true]])),
            ("http://acde.local:8080/", serde_json::json!([])),
            ("file:///etc/passwd", serde_json::json!([["file", true]])),
        ] {
            let entitled = at(url, schemes);
            assert!(entitled.resources.is_empty() && entitled.package.is_empty(), "{url}");
            assert!(entitled.schemes.is_empty() && !entitled.serves_schemes, "{url}");
        }
        for (url, schemes) in [
            ("http://acde.local/index.html", serde_json::json!([])),
            ("app://main/index.html", serde_json::json!([["app", true]])),
            ("plain://main/index.html", serde_json::json!([["plain", false]])),
        ] {
            let entitled = at(url, schemes);
            assert_eq!((entitled.resources.len(), entitled.package.len(), entitled.serves_schemes), (1, 1, true), "{url}");
        }
    }

    #[test]
    fn a_page_sees_its_roots_prefixes_but_not_their_folders_or_its_page_file() {
        let init = serde_json::json!({ "kind": "desktop", "name": "d", "page": "/d/index.html", "resources": [{ "prefix": "/ui/", "dirs": ["/d/dist/ui/"] }] });
        let shown: serde_json::Value = serde_json::from_str(&Entitled::launched(&init).shown(init)).unwrap();
        assert_eq!(shown, serde_json::json!({ "kind": "desktop", "name": "d", "resources": [{ "prefix": "/ui/", "dirs": [] }] }));
    }

    #[test]
    fn a_frame_gets_its_parents_roots_only_at_the_apps_origin() {
        let parent = || vec![crate::render::Resource { prefix: "/".into(), dirs: vec!["/apps/x/".into()] }];
        for url in ["http://acde.local/sub/frame.html", "http://acde.local:80/", "blob:http://acde.local/5f0c"] {
            let entitled = Entitled::frame(&Origin::of_url(url, &[]), true, parent());
            assert_eq!((resources(&entitled).len(), entitled.package.len()), (1, 1), "{url}");
        }
        let others = ["https://example.com/", "http://acde.local.evil/", "http://acde.local:8080/", "app://acde.local/", "blob:https://example.com/5f0c"];
        for url in others.into_iter().chain(["about:blank", "about:srcdoc", "data:text/html,<p>", "not a url"]) {
            let entitled = Entitled::frame(&Origin::of_url(url, &[]), false, parent());
            assert!(entitled.resources.is_empty() && entitled.package.is_empty() && entitled.page.is_none() && !entitled.serves_schemes, "{url:?}");
        }
    }

    #[test]
    fn an_opaque_frame_the_app_supplied_reaches_the_package_but_reads_none_of_it() {
        let parent = vec![crate::render::Resource { prefix: "/".into(), dirs: vec!["/apps/x/".into()] }];
        let entitled = Entitled::frame(&Origin::opaque(), true, parent);
        assert!(entitled.resources.is_empty(), "no readable roots for an opaque origin");
        assert_eq!(entitled.package.len(), 1, "its no-cors requests to the package are answered from Rust");
        assert!(entitled.prefixes().as_array().is_some_and(Vec::is_empty), "the page is told of no roots");
    }
}
