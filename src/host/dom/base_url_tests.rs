use crate::host::origin::{self, Realm};
use crate::render::{Load, Loader, Options, Resource};

const IMAGE: &str = "http://acde.local/media/a.png";

fn read_from_disk(page: &str, said: Option<&str>) -> bool {
    read_from_disk_in(serde_json::json!({ "kind": "window", "url": page }), said)
}

fn read_from_disk_in(init: serde_json::Value, said: Option<&str>) -> bool {
    let page = init["url"].as_str().unwrap_or_default().to_owned();
    let dir = std::env::temp_dir().join(format!("acde-base-url-{}-{}", std::process::id(), uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    let realm = Realm::window(&init).held();
    let loads = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = loads.clone();
    let options = Options {
        base_url: Some("http://acde.local/".into()),
        resources: Some(vec![Resource { prefix: "/media/".into(), dirs: vec![dir.to_string_lossy().into_owned()] }]),
        loader: Some(Loader::new(move |load: Load| sink.lock().unwrap().push((load.url.clone(), load.served)))),
        ..Default::default()
    };
    let said = said.map_or_else(String::new, |url| format!("dom.setBaseUrl({url:?});"));
    let html = format!("<body><div id=b style='width:10px;height:10px;background-image:url({IMAGE})'></div></body>");
    let script = format!(
        "{said} dom.parseDocument({html:?}); const b = dom.getElementById('b'); dom.computedStyle(b, '', 'background-image'); dom.layoutRect(b); 'drawn'"
    );
    let drawn = crate::host::j8web::test_page(
        &[("dom", super::natives::DOM)],
        move || {
            origin::adopt(realm);
            super::open_document(400, 300, 1.0, &options, Box::new(|| {})).expect("a document");
        },
        |eval| eval(&script),
    );
    assert_eq!(drawn, "drawn");
    _ = std::fs::remove_dir_all(&dir);
    let loads = loads.lock().unwrap();
    assert!(loads.iter().any(|(url, _)| url == IMAGE), "{page} asked for the image: {loads:?}");
    loads.iter().any(|(url, served)| url == IMAGE && *served)
}

#[test]
fn the_apps_page_reads_its_files_from_disk() {
    assert!(read_from_disk("http://acde.local/", Some("http://acde.local/a/b.html")));
    assert!(read_from_disk("http://acde.local/", None));
}

#[test]
fn a_page_of_another_origin_does_not_become_the_apps_by_naming_its_url() {
    assert!(!read_from_disk("https://site.example/", Some("https://site.example/")));
    assert!(!read_from_disk("https://site.example/", Some("http://acde.local/")), "setBaseUrl to the app's URL");
    assert!(!read_from_disk("https://site.example/", None), "before the page names its URL");
}

#[test]
fn an_app_schemes_page_stays_another_origin_to_the_apps_files() {
    let init = serde_json::json!({ "kind": "window", "url": "vscode-file://vscode-app/x.html", "schemes": [["vscode-file", true]] });
    assert!(!read_from_disk_in(init.clone(), Some("vscode-file://vscode-app/x.html")));
    assert!(!read_from_disk_in(init, Some("http://acde.local/")), "setBaseUrl to the app's home URL");
}
