use super::*;

fn dialled_from(url: &str) -> String {
    let realm = crate::host::origin::Realm::at(url).held();
    let dir = std::env::temp_dir().join("acde-dial-test-sockets");
    crate::host::j8web::test_page(
        &[("backend", BACKEND)],
        move || {
            crate::host::origin::adopt(realm);
            adopt(Config { sockets: Some(dir), ..Config::default() });
        },
        |eval| {
            let dialled = eval(
                "(() => { try { backend.request(3000, 'GET', '/x', [], undefined, () => {}, false); return 'dialled' } catch (e) { return e.message } })()",
            );
            crate::host::origin::clear();
            clear();
            dialled
        },
    )
}

#[test]
fn only_the_apps_own_documents_dial_its_backend() {
    assert_eq!(dialled_from("http://acde.local/"), "dialled");
    for url in ["https://evil.example/", "http://localhost:3000/", "data:text/html,x"] {
        let refused = dialled_from(url);
        assert!(refused.contains("only a document of the app's own origin"), "{url}: {refused}");
    }
}
