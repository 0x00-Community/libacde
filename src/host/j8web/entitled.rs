use std::path::PathBuf;

#[derive(Clone, Debug, Default)]
pub(crate) struct Entitled {
    pub resources: Vec<crate::render::Resource>,
    pub page: Option<PathBuf>,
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

impl Entitled {
    pub(crate) fn launched(init: &serde_json::Value) -> Self {
        let kind = init.get("kind").and_then(serde_json::Value::as_str);
        let page = (kind == Some("desktop")).then(|| init.get("page").and_then(serde_json::Value::as_str).map(PathBuf::from)).flatten();
        Self { resources: resources_of(init), page }
    }

    pub(crate) fn frame(url: Option<&str>, parent: Vec<crate::render::Resource>) -> Self {
        let own = url.and_then(|url| url::Url::parse(url).ok()).is_some_and(|url| url.origin().ascii_serialization() == crate::host::dom::ORIGIN);
        Self { resources: if own { parent } else { Vec::new() }, ..Self::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::Entitled;

    fn resources(entitled: &Entitled) -> Vec<(String, Vec<String>)> {
        entitled.resources.iter().map(|r| (r.prefix.clone(), r.dirs.clone())).collect()
    }

    #[test]
    fn a_launched_page_takes_its_roots_and_page_from_the_launcher_init() {
        let init = serde_json::json!({
            "kind": "window", "app": { "id": "x" },
            "resources": [{ "prefix": "/", "dirs": ["/apps/x/"] }, { "prefix": "/media/", "dirs": ["/lent/"] }],
            "schemes": [["APP", true], ["plain", false], [1, true]],
            "page": "/etc/passwd",
        });
        let entitled = Entitled::launched(&init);
        assert_eq!(resources(&entitled), vec![("/".into(), vec!["/apps/x/".into()]), ("/media/".into(), vec!["/lent/".into()])]);
        assert_eq!(entitled.page, None, "only a desktop has a page file");
        let desktop = Entitled::launched(&serde_json::json!({ "kind": "desktop", "page": "/d/index.html", "schemes": [["app", true]] }));
        assert_eq!(desktop.page.as_deref(), Some(std::path::Path::new("/d/index.html")));
        assert!(Entitled::launched(&serde_json::json!({ "kind": "window", "resources": "/" })).resources.is_empty());
    }

    #[test]
    fn a_frame_gets_its_parents_roots_only_at_the_apps_origin() {
        let parent = || vec![crate::render::Resource { prefix: "/".into(), dirs: vec!["/apps/x/".into()] }];
        assert_eq!(resources(&Entitled::frame(Some("http://acde.local/sub/frame.html"), parent())).len(), 1);
        for url in [Some("https://example.com/"), Some("http://acde.local.evil/"), Some("app://acde.local/"), Some("about:blank"), Some("not a url"), None] {
            let entitled = Entitled::frame(url, parent());
            assert!(entitled.resources.is_empty() && entitled.page.is_none(), "{url:?}");
        }
    }
}
