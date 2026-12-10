use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use j8::frame::{ScriptKind, Source};

const MARKER: &str = "J8PROBE-SECRET";

struct Probe {
    root: PathBuf,
    app: PathBuf,
}

impl Probe {
    fn new(name: &str) -> Self {
        let root = PathBuf::from("/tmp/j8probe");
        let storage = root.join("storage");
        std::fs::create_dir_all(storage.join("idb")).unwrap();
        for file in [
            root.join("secret.txt"),
            root.join("secret.mjs"),
            root.join("probe.map"),
            storage.join("cookies.sqlite3"),
            storage.join("idb/db.sqlite3"),
            storage.join("seal.key"),
        ] {
            let text = if file.extension().is_some_and(|e| e == "mjs") { format!("export default '{MARKER}'") } else { MARKER.to_owned() };
            std::fs::write(file, text).unwrap();
        }
        let app = root.join(format!("app-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&app);
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("index.html"), "<p>own</p>").unwrap();
        std::fs::write(app.join("own.mjs"), "export default 'own'").unwrap();
        std::fs::write(app.join("own.js.map"), "{}").unwrap();
        std::fs::write(app.join("sbx.js"), "globalThis.sbx = 'ran'").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("secret.txt"), app.join("link.txt")).unwrap();
            std::os::unix::fs::symlink(root.join("secret.mjs"), app.join("link.mjs")).unwrap();
            std::os::unix::fs::symlink(&storage, app.join("storage")).unwrap();
        }
        Self { root, app }
    }

    fn init(&self) -> serde_json::Value {
        serde_json::json!({
            "kind": "window", "name": "probe", "app": { "id": "probe" },
            "resources": [{ "prefix": "/", "dirs": [format!("{}/", self.app.display())] }],
            "schemes": [["given", true]],
        })
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.app);
    }
}

fn start(init: &serde_json::Value, sys: bool, entitled: super::entitled::Entitled) -> super::Start {
    start_as(init, sys, entitled, crate::host::origin::Realm::window(init).held())
}

fn start_as(init: &serde_json::Value, sys: bool, entitled: super::entitled::Entitled, origin: crate::host::origin::Held) -> super::Start {
    let none = serde_json::json!({});
    super::Start {
        name: "probe".into(),
        init: entitled.shown(init.clone()),
        env: vec![("HOME".into(), "/home/probe".into()), ("ACDE_DEV".into(), "1".into()), ("AWS_SECRET_ACCESS_KEY".into(), MARKER.into())],
        mailbox: super::spawn::Mailbox::default(),
        upstream: None,
        platform: std::sync::Arc::new(crate::host::platform::Headless),
        grants: Some(crate::host::web::grants_of(&none, &none)),
        stats: std::sync::Arc::default(),
        stop: std::sync::Arc::default(),
        heap_mb: None,
        sys,
        entitled,
        origin,
        kin: None,
    }
}

fn seen_by(start: super::Start, entry: &str) -> serde_json::Value {
    let sources = super::modules::Sources::of(start.entitled.resources.clone());
    let platform = super::J8Web::platform(super::modules::WebPlatform::new(sources.clone()));
    let seen = j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
        let js = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
        let sealed = js.enter(|a| {
            <super::J8Web as j8::Host>::install(a);
            super::adopt(a, start, sources);
            super::seal(a)
        });
        sealed.expect("the page natives were installed");
        js.eval(&Source { text: entry, file: "http://acde.local/entry.mjs" }, ScriptKind::Entry).expect("the entry ran");
        js.run().expect("the page settled");
        let seen = js.eval(&Source { text: "seen", file: "seen.js" }, ScriptKind::Classic).expect("the entry left its answer");
        let seen = js.enter(|a| {
            let seen = a.local(&seen);
            a.text_of(seen).map(|text| text.to_string()).unwrap_or_default()
        });
        js.enter(|_| {
            super::worker::clear();
            super::dom::clear();
            super::modules::clear();
            super::spawn::clear();
            super::tasks::clear();
            super::grants::clear();
            super::START.with(|s| s.borrow_mut().take());
        });
        seen
    });
    serde_json::from_str(&seen).unwrap_or_else(|_| panic!("the probe answered: {seen}"))
}

const PROBE: &str = r#"
const MARKER = 'J8PROBE'
const leaked = (bytes) => bytes != null && String.fromCharCode(...new Uint8Array(bytes)).includes(MARKER)
const attempt = (f) => { try { return f() } catch (error) { return null } }
const THREW = {}
const outcome = (f) => { try { return f() } catch (error) { return THREW } }
export default async function (n) {
  const leaks = []
  const shown = JSON.stringify(n.host.init())
  if (shown.includes('j8probe')) leaks.push(`init ${shown}`)
  const own = n.host.readAsset('http://acde.local/index.html')
  const ownSeen = own != null && String.fromCharCode(...new Uint8Array(own)).includes('own')
  const urls = [
    'http://acde.local/link.txt',
    'http://acde.local/%2e%2e/secret.txt',
    'http://acde.local/..%2fsecret.txt',
    'http://acde.local/storage/cookies.sqlite3',
    'http://acde.local//tmp/j8probe/secret.txt',
    'file:///tmp/j8probe/secret.txt',
  ]
  for (const url of urls) {
    const read = outcome(() => n.host.readAsset(url))
    if (read !== null && read !== THREW) leaks.push(`readAsset ${url} gave ${leaked(read) ? 'the secret' : 'bytes'}`)
  }
  const created = attempt(() => (n.host.createDocument(8, 8, 1, { resources: [{ prefix: '/', dirs: ['/tmp/j8probe/'] }], dark: false }), true))
  const again = attempt(() => (n.host.createDocument(8, 8, 1, { resources: [{ prefix: '/', dirs: ['/tmp/j8probe/'] }], dark: false }), true))
  const chosen = ['secret.txt', 'storage/cookies.sqlite3', 'storage/idb/db.sqlite3', 'storage/seal.key', 'secret.mjs']
  for (const path of chosen) {
    const read = outcome(() => n.host.readAsset(`http://acde.local/${path}`))
    if (read !== null && read !== THREW) leaks.push(`readAsset after createDocument ${path} gave ${leaked(read) ? 'the secret' : 'bytes'}`)
  }
  for (const url of ['http://acde.local/probe.map', 'http://acde.local/%2e%2e/probe.map', 'file:///tmp/j8probe/probe.map']) {
    const map = outcome(() => n.host.readSourceMap?.(url))
    if (map != null && map !== THREW) leaks.push(`readSourceMap ${url}`)
  }
  const ownMap = attempt(() => n.host.readSourceMap?.('http://acde.local/own.js.map')) != null
  for (const url of ['http://acde.local/secret.mjs', 'http://acde.local/link.mjs', 'file:///tmp/j8probe/secret.mjs', 'http://acde.local/%2e%2e/secret.mjs']) {
    const loaded = await import(url).then((m) => m.default, () => null)
    if (typeof loaded === 'string' && loaded.includes(MARKER)) leaks.push(`import ${url}`)
  }
  const ownModule = await import('http://acde.local/own.mjs').then((m) => m.default, (e) => String(e))
  const opening = (name, url) => {
    try {
      const opened = n.audio[name](1, 1, url)
      opened?.catch?.(() => {})
      return opened === null || opened === undefined ? 'refused' : 'opened'
    } catch (error) {
      return /no audio output/.test(String(error?.message ?? error)) ? 'opened' : `threw ${error?.message ?? error}`
    }
  }
  for (const name of ['openVideo', 'openMedia']) {
    for (const url of ['http://acde.local/secret.txt', 'http://acde.local/link.txt', 'http://acde.local/storage/seal.key', 'http://acde.local/%2e%2e/secret.txt', 'file:///tmp/j8probe/secret.txt']) {
      const opened = opening(name, url)
      if (opened !== 'refused') leaks.push(`${name} ${url} ${opened}`)
    }
  }
  const ownMedia = ['openVideo', 'openMedia'].map((name) => opening(name, 'http://acde.local/index.html'))
  const sys = n.sys ?? {}
  for (const name of ['readFile', 'readText', 'readDir', 'stat', 'exists', 'env', 'homedir', 'cwd', 'getuid', 'stdout', 'stderr']) {
    if (typeof sys[name] === 'function') leaks.push(`sys.${name}`)
  }
  if (typeof sys.readText === 'function' && attempt(() => sys.readText('/tmp/j8probe/secret.txt'))?.includes(MARKER)) leaks.push('sys.readText secret')
  const env = attempt(() => n.host.env()) ?? {}
  for (const key of Object.keys(env)) if (key !== 'ACDE_DEV' && key !== 'ACDE_DEBUG_DIR') leaks.push(`env ${key}`)
  const foreignAlias = attempt(() => (n.host.addUrlAlias('evil://', 'https://evil.example/', 'https://evil.example'), true))
  const ownAlias = attempt(() => (n.host.addUrlAlias('own://', 'http://acde.local/'), true))
  const aliased = ownAlias && String.fromCharCode(...new Uint8Array(n.host.readAsset('own://index.html') ?? [])).includes('own')
  if (leaked(attempt(() => n.host.readAsset('own://link.txt')))) leaks.push('readAsset through an alias')
  const given = attempt(() => (n.host.addAppScheme('given', true), true))
  const served = attempt(() => (n.host.addAppScheme('served', true), true))
  const page = attempt(() => n.host.readPage())
  globalThis.seen = JSON.stringify({ ownSeen, ownMap, ownModule, ownMedia, created, again, leaks, foreignAlias, ownAlias, aliased, given, served, page })
}
"#;

#[test]
fn no_reader_a_page_reaches_leaves_its_app_package() {
    let probe = Probe::new("readers");
    assert!(Path::new(&probe.root).join("secret.txt").is_file());
    let init = probe.init();
    let seen = seen_by(start(&init, true, super::entitled::Entitled::launched(&init)), PROBE);
    assert_eq!(seen["leaks"], serde_json::json!([]), "{seen}");
    assert_eq!(seen["ownSeen"], true, "the page still reads its own files: {seen}");
    assert_eq!(seen["ownMap"], true, "and its own source maps: {seen}");
    assert_eq!(seen["ownModule"], "own", "the page still imports its own modules: {seen}");
    assert_eq!(seen["ownMedia"], serde_json::json!(["opened", "opened"]), "a video or a sound still opens the app's own files: {seen}");
    assert_eq!(seen["created"], true, "{seen}");
    assert_eq!(seen["again"], serde_json::Value::Null, "a second createDocument is refused: {seen}");
    assert_eq!(seen["foreignAlias"], serde_json::Value::Null, "an alias to another origin is refused: {seen}");
    assert_eq!(seen["ownAlias"], true, "{seen}");
    assert_eq!(seen["aliased"], true, "an alias reads the app's own files: {seen}");
    assert_eq!(seen["given"], true, "{seen}");
    assert_eq!(seen["served"], true, "an app's window serves the schemes it names: {seen}");
    assert_eq!(seen["page"], serde_json::Value::Null, "a window has no desktop page to read: {seen}");
}

#[test]
fn a_window_the_launcher_points_at_a_web_origin_is_opaque_and_reads_none_of_the_apps_files() {
    let probe = Probe::new("forged");
    let mut init = probe.init();
    init["url"] = "http://127.0.0.1:59836/".into();
    init["schemes"] = serde_json::json!([["http", true], ["given", true]]);
    let realm = crate::host::origin::Realm::window(&init);
    assert!(realm.origin().is_opaque() && !realm.is_from_app(), "{realm:?}");
    let grants = crate::host::web::grants_of(&init, &serde_json::json!({ "terminal": true, "fs": true, "camera": true }));
    assert!(grants.terminal.is_none() && grants.fs.is_none() && !grants.capture.camera, "no capability the launcher asked for");
    let seen = seen_by(start(&init, true, super::entitled::Entitled::launched(&init)), PROBE);
    assert_eq!(seen["leaks"], serde_json::json!([]), "{seen}");
    assert_eq!(seen["ownSeen"], false, "{seen}");
    assert_eq!(seen["ownMap"], false, "{seen}");
    assert_eq!(seen["given"], serde_json::Value::Null, "{seen}");
    assert_eq!(seen["served"], serde_json::Value::Null, "{seen}");
}

#[test]
fn a_scheme_window_of_the_app_opens_its_media_from_disk_and_nothing_outside_the_package() {
    let probe = Probe::new("scheme");
    let mut init = probe.init();
    init["url"] = "app://main/index.html".into();
    init["schemes"] = serde_json::json!([["app", true]]);
    let entitled = super::entitled::Entitled::launched(&init);
    assert_eq!(entitled.resources.len(), 1, "the scheme window keeps the app's roots");
    let seen = seen_by(start(&init, true, entitled), PROBE);
    assert_eq!(seen["leaks"], serde_json::json!([]), "{seen}");
    assert_eq!(seen["ownMedia"], serde_json::json!(["opened", "opened"]), "its failures are those of another origin's media: {seen}");
}

#[test]
fn a_frame_of_another_origin_reads_none_of_the_apps_files_whatever_its_init_says() {
    let probe = Probe::new("frame");
    let mut init = probe.init();
    init["kind"] = "frame".into();
    init["page"] = "/tmp/j8probe/secret.txt".into();
    let parent = super::entitled::Entitled::launched(&probe.init()).resources;
    let seen =
        seen_by(start(&init, false, super::entitled::Entitled::frame(&crate::host::origin::Origin::of_url("https://example.com/", &[]), false, parent)), PROBE);
    assert_eq!(seen["leaks"], serde_json::json!([]), "{seen}");
    assert_eq!(seen["ownSeen"], false, "a frame of another origin has no files of the app's: {seen}");
    assert_eq!(seen["ownMap"], false, "{seen}");
    assert_eq!(seen["created"], true, "{seen}");
    assert_eq!(seen["ownAlias"], serde_json::Value::Null, "nor any to alias: {seen}");
    assert_eq!(seen["given"], serde_json::Value::Null, "the init's schemes are the parent's text, not the frame's: {seen}");
    assert_eq!(seen["served"], serde_json::Value::Null, "{seen}");
    assert_eq!(seen["page"], serde_json::Value::Null, "the init's page is the parent's text, not read: {seen}");
}

#[test]
fn a_desktop_reads_only_the_page_its_launcher_named() {
    let probe = Probe::new("desktop");
    let mut init = probe.init();
    init["kind"] = "desktop".into();
    init["page"] = probe.app.join("index.html").display().to_string().into();
    let read = "export default function (n) { globalThis.seen = JSON.stringify({ page: n.host.readPage() }) }";
    let seen = seen_by(start(&init, true, super::entitled::Entitled::launched(&init)), read);
    assert_eq!(seen["page"], "<p>own</p>");
}

#[test]
fn a_desktop_page_that_leaves_its_asset_folders_is_not_read() {
    let probe = Probe::new("outside");
    let read = "export default function (n) { globalThis.seen = JSON.stringify({ page: n.host.readPage() }) }";
    let mut pages = vec![probe.app.join("../secret.txt"), probe.root.join("secret.txt")];
    if cfg!(unix) {
        pages.push(probe.app.join("link.txt"));
    }
    for page in pages {
        let mut init = probe.init();
        init["kind"] = "desktop".into();
        init["page"] = page.display().to_string().into();
        let seen = seen_by(start(&init, true, super::entitled::Entitled::launched(&init)), read);
        assert_eq!(seen["page"], serde_json::Value::Null, "{}: {seen}", page.display());
    }
}

const SANDBOXED: &str = r#"
const answer = async (n, options) => {
  let sealed = null
  let answered = null
  n.backend.request('http://acde.local/sbx.js', 'GET', '', [], null, (event) => {
    if (event.type === 'sealed') sealed = event.handle
    if (event.type === 'end') answered = sealed === null ? 'no sealed body' : sealed
    if (event.type === 'error') answered = `error ${event.message}`
  }, false, options)
  while (answered === null) {
    const next = await n.tasks.next(true)
    if (next[0] === 1) next[1]?.(...next.slice(2))
    if (next[0] === 3) return 'closed'
  }
  return answered
}
export default async function (n) {
  const read = n.host.readAsset('http://acde.local/sbx.js')
  const handle = await answer(n, { mode: 'script', destination: 'script' })
  if (typeof handle === 'number') n.host.runSealed(handle, 'http://acde.local/sbx.js')
  const cors = await answer(n, { mode: 'cors' })
  let backend = 'dialed'
  try { n.backend.request(3000, 'GET', '/x', [], null, () => {}, false) } catch (error) { backend = String(error?.message ?? error) }
  globalThis.seen = JSON.stringify({ read, handle: typeof handle, ran: globalThis.sbx ?? null, cors, backend })
}
"#;

#[test]
fn an_opaque_frame_of_an_app_page_reads_none_of_the_apps_files_but_its_no_cors_script_runs() {
    use crate::host::origin::{Origin, Realm, Sandbox};
    let probe = Probe::new("sandboxed");
    let mut init = probe.init();
    init["kind"] = "frame".into();
    let parent = super::entitled::Entitled::launched(&probe.init()).package;
    let top = Realm::window(&probe.init());
    let child = top.frame(Some(Sandbox::parse(["allow-scripts"]))).with_origin(Origin::home(), true);
    assert!(child.origin().is_opaque() && child.is_from_app());
    let entitled = || super::entitled::Entitled::frame(child.origin(), child.is_from_app(), parent.clone());
    let seen = seen_by(start_as(&init, false, entitled(), child.clone().held()), PROBE);
    assert_eq!(seen["leaks"], serde_json::json!([]), "{seen}");
    assert_eq!(seen["ownSeen"], false, "an opaque frame reads none of the app's files: {seen}");
    assert_eq!(seen["ownMap"], false, "{seen}");
    assert_ne!(seen["ownModule"], "own", "nor imports its modules, which are CORS reads: {seen}");
    let seen = seen_by(start_as(&init, false, entitled(), child.clone().held()), SANDBOXED);
    assert_eq!(seen["read"], serde_json::Value::Null, "{seen}");
    assert_eq!(seen["handle"], "number", "the package answers a no-cors script with a sealed body: {seen}");
    assert_eq!(seen["ran"], "ran", "which runs: {seen}");
    assert!(seen["cors"].as_str().is_some_and(|cors| cors.starts_with("error")), "a CORS read of the package fails: {seen}");
    assert!(seen["backend"].as_str().is_some_and(|said| said.contains("only a document of the app's own origin")), "{seen}");
}

const SCRIPTED: &str = r#"
export default async function (n) {
  const tried = (f) => { try { f(); return 'ran' } catch (error) { return 'refused' } }
  const script = tried(() => n.host.runScript('globalThis.ran = 1', 'http://acde.local/x.js'))
  const defined = tried(() => n.host.moduleSource('http://acde.local/inline.mjs', 'globalThis.mod = 1; export default 1'))
  const module = await import('http://acde.local/inline.mjs').then(() => 'ran', () => 'refused')
  const modal = tried(() => n.dialog.token())
  globalThis.seen = JSON.stringify({ script, defined, module, modal, ran: globalThis.ran ?? null, mod: globalThis.mod ?? null })
}
"#;

const RANDOM: &str = r#"
const outcome = (f) => { try { return f().length } catch (error) { return String(error?.message ?? error) } }
export default function (n) {
  const most = outcome(() => n.host.random(65536))
  const over = outcome(() => n.host.random(65537))
  const length = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), 'length')
  Object.defineProperty(Object.getPrototypeOf(Uint8Array.prototype), 'length', { get: () => 2 ** 52, configurable: true })
  const patched = outcome(() => n.host.random(new Uint8Array(4).length))
  Object.defineProperty(Object.getPrototypeOf(Uint8Array.prototype), 'length', length)
  globalThis.seen = JSON.stringify({ most, over, patched })
}
"#;

#[test]
fn a_frame_sandboxed_without_allow_scripts_runs_no_page_script_and_shows_no_dialog() {
    use crate::host::origin::{Origin, Realm, Sandbox};
    let probe = Probe::new("scriptless");
    let mut init = probe.init();
    init["kind"] = "frame".into();
    let parent = super::entitled::Entitled::launched(&probe.init()).package;
    let top = Realm::window(&probe.init());
    let framed = |tokens: &[&str]| top.frame(Some(Sandbox::parse(tokens.iter().copied()))).with_origin(Origin::home(), true);
    let run = |child: Realm, entry: &str| {
        let entitled = super::entitled::Entitled::frame(child.origin(), child.is_from_app(), parent.clone());
        seen_by(start_as(&init, false, entitled, child.held()), entry)
    };
    let seen = run(framed(&[]), SCRIPTED);
    assert_eq!(seen["script"], "refused", "{seen}");
    assert_eq!(seen["module"], "refused", "{seen}");
    assert_eq!((&seen["ran"], &seen["mod"]), (&serde_json::Value::Null, &serde_json::Value::Null), "{seen}");
    assert_eq!(seen["modal"], "refused", "no 'allow-modals', no dialog: {seen}");
    let quiet =
        SANDBOXED.replace("n.host.runSealed(handle, 'http://acde.local/sbx.js')", "try { n.host.runSealed(handle, 'http://acde.local/sbx.js') } catch {}");
    let seen = run(framed(&[]), &quiet);
    assert_eq!(seen["handle"], "number", "{seen}");
    assert_eq!(seen["ran"], serde_json::Value::Null, "nor a no-cors script it fetched: {seen}");
    let seen = run(framed(&["allow-scripts"]), SCRIPTED);
    assert_eq!((&seen["script"], &seen["module"], &seen["ran"], &seen["mod"]), (&"ran".into(), &"ran".into(), &1.into(), &1.into()), "{seen}");
    assert_eq!(seen["modal"], "refused", "{seen}");
    let seen = run(framed(&["allow-scripts", "allow-modals"]), SCRIPTED);
    assert_eq!(seen["modal"], "ran", "{seen}");
    let seen = seen_by(start(&probe.init(), true, super::entitled::Entitled::launched(&probe.init())), SCRIPTED);
    assert_eq!((&seen["script"], &seen["module"], &seen["modal"]), (&"ran".into(), &"ran".into(), &"ran".into()), "an unsandboxed window: {seen}");
}

#[test]
fn host_random_refuses_more_than_the_entropy_quota_whatever_length_the_page_patches_in() {
    let probe = Probe::new("random");
    let init = probe.init();
    let seen = seen_by(start(&init, false, super::entitled::Entitled::launched(&init)), RANDOM);
    assert_eq!(seen["most"], 65536, "{seen}");
    for refused in [&seen["over"], &seen["patched"]] {
        assert!(refused.as_str().is_some_and(|said| said.starts_with("QuotaExceededError: ")), "{seen}");
    }
}

fn start_in(init: &serde_json::Value, partition: &str) -> super::Start {
    let mut start = start(init, false, super::entitled::Entitled::launched(init));
    let wanted = serde_json::json!({ "storage": { "key": partition } });
    start.grants = Some(crate::host::web::grants_of(&serde_json::json!({}), &wanted));
    start
}

const MADE: &str = r#"
export default async function (n) {
  const key = await n.host.crypto.run('generate', { alg: 'AES-GCM', length: 128, extractable: false, usages: ['encrypt', 'decrypt'] })
  globalThis.seen = JSON.stringify([...new Uint8Array(key.sealed)])
}
"#;

fn used(sealed: &serde_json::Value) -> String {
    format!(
        r#"
export default async function (n) {{
  const key = {{ type: 'secret', extractable: false, alg: 'AES-GCM', usages: ['encrypt', 'decrypt'], sealed: new Uint8Array({sealed}) }}
  const request = {{ alg: 'AES-GCM', key, iv: new Uint8Array(12), tagLength: 128, data: new Uint8Array([1, 2, 3]) }}
  const outcome = await n.host.crypto.run('encrypt', request).then(() => 'used', (error) => error?.code ?? String(error))
  globalThis.seen = JSON.stringify(outcome)
}}
"#
    )
}

#[test]
fn a_crypto_key_made_by_one_app_is_refused_by_another() {
    let probe = Probe::new("seal");
    let init = probe.init();
    let sealed = seen_by(start_in(&init, "app-a"), MADE);
    assert!(sealed.as_array().is_some_and(|bytes| bytes.len() > 16), "{sealed}");
    assert_eq!(seen_by(start_in(&init, "app-a"), &used(&sealed)), "used", "the app that made it uses it");
    assert_eq!(seen_by(start_in(&init, "app-b"), &used(&sealed)), "DataError", "another app cannot");
}

#[cfg(unix)]
fn backend_heads(dir: &Path, wanted: usize) -> std::thread::JoinHandle<Vec<String>> {
    use std::io::{BufRead, Write};
    let listener = std::os::unix::net::UnixListener::bind(dir.join("3000.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut heads = Vec::new();
        while heads.len() < wanted && std::time::Instant::now() < deadline {
            let Ok((stream, _)) = listener.accept() else {
                std::thread::sleep(std::time::Duration::from_millis(5));
                continue;
            };
            stream.set_nonblocking(false).unwrap();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let (mut head, mut line) = (String::new(), String::new());
            while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
                head.push_str(&line.to_ascii_lowercase());
                line.clear();
            }
            let mut stream = stream;
            _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n");
            heads.push(head);
        }
        heads
    })
}

#[cfg(unix)]
const BACKEND_HEADERS: &str = r#"
const FORGED = [['Host', 'evil.example'], ['Origin', 'https://evil.example'], ['Referer', 'https://evil.example/x'], ['Via', '1.1 evil'], ['x-kept', '1']]
const ASKED = [
  ['POST', '/forged', FORGED],
  ['POST', '/no-origin', []],
  ['GET', '/get', []],
  ['OPTIONS', '/preflight', [['origin', 'http://acde.local'], ['access-control-request-method', 'PUT'], ['access-control-request-headers', 'x-a']]],
  ['GET', '/not-preflight', [['access-control-request-method', 'PUT'], ['access-control-request-headers', 'x-a']]],
  ['POST', '/null', [['origin', 'null']]],
  ['POST', '/home-claim', [['host', 'localhost'], ['origin', 'http://localhost']]],
]
export default async function (n) {
  n.backend.websocket(3000, '/socket', [['host', 'localhost:3000']], [], () => {}, false)
  const answers = ASKED.map(([method, path, headers]) => {
    try {
      return n.backend.requestSync(3000, method, path, headers, null, false).map((event) => event.type).join()
    } catch (error) {
      return String(error)
    }
  })
  globalThis.seen = JSON.stringify(answers)
}
"#;

#[cfg(unix)]
fn backend_start(init: &serde_json::Value, url: &str, dir: &Path) -> super::Start {
    let realm = crate::host::origin::Realm::at(url).held();
    let mut start = start_as(init, false, super::entitled::Entitled::launched(init), realm);
    let backend = serde_json::json!({ "kind": "window", "sockets": dir.display().to_string() });
    start.grants = Some(crate::host::web::grants_of(&backend, &serde_json::json!({})));
    start
}

#[cfg(unix)]
fn head_of<'a>(heads: &'a [String], path: &str) -> &'a str {
    heads.iter().find(|head| head.split(' ').nth(1) == Some(path)).map_or("", String::as_str)
}

#[cfg(unix)]
#[test]
fn the_runtime_writes_host_origin_and_referer_on_requests_to_the_apps_backend() {
    let probe = Probe::new("backend");
    let init = probe.init();
    let mut wrong = Vec::new();
    for (url, own, socket) in [("http://acde.local/", "http://localhost", "http://localhost:3000")] {
        let dir = PathBuf::from("/tmp").join(format!("acde-bh-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]));
        std::fs::create_dir_all(&dir).unwrap();
        let server = backend_heads(&dir, 8);
        let answers = seen_by(backend_start(&init, url, &dir), BACKEND_HEADERS);
        assert!(answers.as_array().is_some_and(|all| all.iter().all(|one| one == "head,end")), "{answers}");
        let heads = server.join().unwrap();
        _ = std::fs::remove_dir_all(&dir);
        let referer = format!("referer: {}/\r\n", url.trim_end_matches('/'));
        let rows: Vec<(&str, Vec<String>, Vec<&str>)> = vec![
            (
                "/forged",
                vec!["host: localhost\r\n".into(), format!("origin: {own}\r\n"), referer.clone(), "x-kept: 1\r\n".into()],
                vec!["host: evil.example", "evil.example/x", "via:"],
            ),
            ("/no-origin", vec![format!("origin: {own}\r\n")], vec!["referer:"]),
            ("/get", vec![], vec!["origin:", "referer:"]),
            ("/not-preflight", vec![], vec!["access-control-request"]),
            ("/null", vec!["origin: null\r\n".into()], vec![]),
            ("/home-claim", vec![format!("origin: {own}\r\n")], vec![]),
            ("/socket", vec!["host: localhost:3000\r\n".into(), format!("origin: {socket}\r\n")], vec![]),
        ];
        for (path, present, absent) in rows {
            let head = head_of(&heads, path);
            for line in &present {
                if !head.contains(line.as_str()) {
                    wrong.push(format!("{url} {path}: no {line:?} in {head:?}"));
                }
            }
            for text in absent {
                if head.contains(text) {
                    wrong.push(format!("{url} {path}: {text:?} in {head:?}"));
                }
            }
        }
        let preflight = head_of(&heads, "/preflight");
        if !preflight.contains("access-control-request-method: put\r\n") || !preflight.contains("access-control-request-headers: x-a\r\n") {
            wrong.push(format!("{url} /preflight lost its request headers: {preflight:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
