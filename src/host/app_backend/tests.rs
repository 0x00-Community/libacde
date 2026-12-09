use super::*;
use crate::runtime::{Dial, FetchClient, FetchEvent};
use std::fs;
use std::path::Path;

#[test]
fn native_application_backend_serves_binary_rpc_and_resolves_its_package_graph() {
    let scratch = std::env::temp_dir().join(format!("acde-app-backend-{}", uuid::Uuid::new_v4()));
    let outer = scratch.join("package");
    let backend = outer.join("backend");
    let data = scratch.join("data/smoke");
    let graph_key = "a".repeat(64);
    let graph = backend.join(".acde-pm/graphs").join(&graph_key);
    let worker = backend.join(if cfg!(windows) { "workers/echo.exe" } else { "workers/echo" });
    fs::create_dir_all(worker.parent().unwrap()).unwrap();
    let worker_source = scratch.join("echo.rs");
    fs::write(
        &worker_source,
        r#"
use std::io::{Read, Write};
fn main() -> std::io::Result<()> {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    eprint!("worker-stderr");
    let mut bytes = [0; 65536];
    loop {
        let count = input.read(&mut bytes)?;
        if count == 0 { return Ok(()); }
        output.write_all(&bytes[..count])?;
        output.flush()?;
    }
}
"#,
    )
    .unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let compile = std::process::Command::new(rustc).arg("--edition=2024").arg(&worker_source).arg("-o").arg(&worker).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    fs::create_dir_all(graph.join("p0")).unwrap();
    fs::write(backend.join(".acde-pm/current"), graph_key).unwrap();
    fs::write(graph.join("graph.json"), r#"{"dependencies":{"hello":"p0"},"packages":{"p0":{"name":"hello","dependencies":{}}}}"#).unwrap();
    fs::write(graph.join("p0/package.json"), r#"{"exports":{".":{"acde":"./main.mjs"}}}"#).unwrap();
    fs::write(graph.join("p0/main.mjs"), "export default 'héllo'").unwrap();
    fs::write(backend.join("helper.mjs"), "export default 17").unwrap();
    fs::write(backend.join("server.mjs"), r#"
import label from 'hello'
import expected from './helper.mjs'
import { data, info, signal, spawnWorker } from 'acde:backend'
export default {
  async shutdown() { await data.writeFile('shutdown', new TextEncoder().encode(String(signal.aborted))) },
  async fetch(request) {
    if (new URL(request.url).pathname === '/health') {
      const input = new Uint8Array([0xff, 97, 98, 99, 0x00])
      const digest = crypto.subtle.digest({ name: 'sha-256' }, input.subarray(1, 4))
      if (!(digest instanceof Promise)) throw new Error('digest did not return a Promise')
      input.fill(0)
      const sha256 = await digest
      const hex = (bytes) => Array.from(new Uint8Array(bytes), (byte) => byte.toString(16).padStart(2, '0')).join('')
      if (!(sha256 instanceof ArrayBuffer) || hex(sha256) !== 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad') {
        throw new Error('bad SHA-256 or input was not copied')
      }
      const view = new DataView(new Uint8Array([0xff, 97, 98, 99, 0x00]).buffer, 1, 3)
      const sha512 = await crypto.subtle.digest('SHA-512', view)
      if (!(sha512 instanceof ArrayBuffer) || hex(sha512) !== 'ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f') {
        throw new Error('bad SHA-512 or view offset')
      }
      if (await crypto.subtle.digest('MD5', view).then(() => '', (e) => e.name) !== 'NotSupportedError' ||
          await crypto.subtle.digest('SHA-256', {}).then(() => '', (e) => e.name) !== 'TypeError') {
        throw new Error('bad digest rejection')
      }
      return Response.json({ id: info.id, text: new TextDecoder().decode(new TextEncoder().encode(label)) })
    }
    try {
    if (typeof process !== 'undefined' || typeof Bun !== 'undefined' || signal.aborted) throw new Error('wrong realm')
    const input = new Uint8Array(await request.arrayBuffer())
    if (new DataView(input.buffer).getUint8(0) !== expected) throw new Error('wrong input')
    const parts = []
    const diagnostics = []
    const worker = spawnWorker(new URL(info.os === 'win32' ? './workers/echo.exe' : './workers/echo', import.meta.url), [], { stdout: (bytes) => parts.push(bytes), stderr: (bytes) => diagnostics.push(new TextDecoder().decode(bytes)) })
    if (!worker.pid) throw new Error('no worker pid')
    await worker.write(input)
    await worker.closeStdin()
    if ((await worker.exited).code !== 0 || diagnostics.join('') !== 'worker-stderr') throw new Error('worker failed')
    await data.writeFile('state', new TextEncoder().encode('persisted'))
    if (new TextDecoder().decode(await data.readFile('state')) !== 'persisted') throw new Error('data was not saved')
    if (await data.readFile('../private').then(() => true, () => false)) throw new Error('escaped app data')
    const answer = new Uint8Array(parts.reduce((length, part) => length + part.length, 0))
    let at = 0
    for (const part of parts) { answer.set(part, at); at += part.length }
    return new Response(answer, { status: 202, headers: { 'x-echo': 'ok' } })
    } catch (error) { return new Response(String(error.stack ?? error), { status: 599 }) }
  }
}
"#).unwrap();
    let opts = serde_json::json!({
        "route": "app-backend:991", "app": "smoke", "entry": "/app/smoke/backend/server.mjs",
        "root": outer, "dirs": [backend], "data": data, "port": 7311, "env": {},
    });
    let platform = BackendRuntime::platform(DefaultPlatform::default());
    j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
        let launcher = BackendRuntime::runtime(set, j8::executor::Executor::default()).unwrap();
        assert!(launcher.eval_module("import 'acde:backend'", "test:no-backend").is_err());
        launcher.enter(move |a| {
            let _ = a.take_exception();
            let target = a.object();
            dom::install(a, target, LAUNCHER).unwrap();
            dom::set_values(a, target, vec![("options", Value::Json(opts))]).unwrap();
            let run = a.eval_code("(host) => host.startAppBackend(host.options, () => {}, () => {})", j8::frame::CodeKind::Script).unwrap();
            a.call(run, JsValue::Undefined, &[target.into()]).unwrap();
        });
    });
    let large = std::env::var_os("ACDE_BACKEND_LARGE_TEST").is_some();
    let timeout = Duration::from_secs(if large { 90 } else { 15 });
    let exchange = |method: &str, path: &str, body: Option<Vec<u8>>| {
        let (send, receive) = std::sync::mpsc::channel();
        let client = FetchClient::default();
        client
            .request(
                Dial::App { app: "app-backend:991".into(), port: 7311 },
                method.into(),
                path.into(),
                vec![],
                body.map(|body| Upload::Bytes(body.into())),
                Arc::new(move |event, done| {
                    let sent = send.send(event).is_ok();
                    _ = done.send(());
                    sent
                }),
            )
            .unwrap();
        let mut status = None;
        let mut headers = vec![];
        let mut bytes = vec![];
        loop {
            match receive.recv_timeout(timeout).unwrap_or_else(|error| panic!("{method} {path} after status {status:?} and {} bytes: {error}", bytes.len())) {
                FetchEvent::Head { status: got, headers: given, .. } => {
                    status = Some(got);
                    headers = given;
                }
                FetchEvent::Chunk(chunk) => bytes.extend_from_slice(&chunk),
                FetchEvent::End => return (status.unwrap(), headers, bytes),
                FetchEvent::Error(err) => panic!("{err}"),
                other => panic!("unexpected {other:?}"),
            }
        }
    };
    let (status, _, health) = exchange("GET", "/health", None);
    assert_eq!(status, 200);
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&health).unwrap(), serde_json::json!({"id":"smoke","text":"héllo"}));
    let size = if large { 256 } else { 3 };
    let payload = (0..size * 1024 * 1024).map(|index| (index + 17) as u8).collect::<Vec<_>>();
    let (status, headers, response) = exchange("POST", "/rpc", Some(payload.clone()));
    assert_eq!(status, 202, "{}", String::from_utf8_lossy(&response[..response.len().min(2048)]));
    assert!(headers.contains(&("x-echo".into(), "ok".into())));
    assert_eq!(response, payload);
    assert_eq!(fs::read_to_string(data.join("state")).unwrap(), "persisted");
    if let Some(endpoint) = Route::running("app-backend:991") {
        endpoint.stop();
    }
    let until = Instant::now() + Duration::from_secs(5);
    while Route::running("app-backend:991").is_some() {
        assert!(Instant::now() < until, "backend did not stop");
        std::thread::sleep(Duration::from_millis(20));
    }
    forget("app-backend:991");
    assert_eq!(fs::read_to_string(data.join("shutdown")).unwrap(), "true");
    fs::remove_dir_all(scratch).unwrap();
}

const PORT: u16 = 7312;

fn launched(route: &str, app: &str, server: &str) -> std::path::PathBuf {
    let scratch = std::env::temp_dir().join(format!("acde-app-backend-{}", uuid::Uuid::new_v4()));
    let backend = scratch.join("package/backend");
    fs::create_dir_all(&backend).unwrap();
    fs::write(backend.join("server.mjs"), server).unwrap();
    launch(route, app, &scratch);
    scratch
}

fn launch(route: &str, app: &str, scratch: &Path) {
    let opts = serde_json::json!({
        "route": route, "app": app, "entry": format!("/app/{app}/backend/server.mjs"),
        "root": scratch.join("package"), "dirs": [scratch.join("package/backend")], "data": scratch.join("data").join(app), "port": PORT, "env": {},
    });
    let platform = BackendRuntime::platform(DefaultPlatform::default());
    j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
        let launcher = BackendRuntime::runtime(set, j8::executor::Executor::default()).unwrap();
        launcher.enter(move |a| {
            let target = a.object();
            dom::install(a, target, LAUNCHER).unwrap();
            dom::set_values(a, target, vec![("options", Value::Json(opts))]).unwrap();
            let run = a.eval_code("(host) => host.startAppBackend(host.options, () => {}, () => {})", j8::frame::CodeKind::Script).unwrap();
            a.call(run, JsValue::Undefined, &[target.into()]).unwrap();
        });
    });
}

fn stopped(route: &str) {
    if let Some(endpoint) = Route::running(route) {
        endpoint.stop();
    }
    let until = Instant::now() + Duration::from_secs(5);
    while Route::running(route).is_some() {
        assert!(Instant::now() < until, "backend did not stop");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn forget(route: &str) {
    let found = lock(&ROUTES).remove(route);
    if let Some(found) = found {
        found.release();
    }
}

fn asked(route: &str, path: &str, patience: Patience) -> Result<(u16, String), String> {
    exchanged(route, "GET", path, None, patience)
}

fn exchanged(route: &str, method: &str, path: &str, body: Option<Upload>, patience: Patience) -> Result<(u16, String), String> {
    let (route, method, path) = (route.to_owned(), method.to_owned(), path.to_owned());
    ntex::rt::System::build().name("acde-backend-test").build(ntex::rt::DefaultRuntime).block_on(async move {
        let headers = body.as_ref().and_then(Upload::size).map(|size| ("content-length".to_owned(), size.to_string())).into_iter().collect();
        let incoming = respond(&route, PORT, method, path, headers, body, patience).await?;
        let Event::Head { status, .. } = incoming.next().await? else { return Err("no response head".to_owned()) };
        let mut body = Vec::new();
        loop {
            match incoming.next().await? {
                Event::Chunk(bytes) => body.extend_from_slice(&bytes),
                Event::End => return Ok((status, String::from_utf8_lossy(&body).into_owned())),
                Event::Head { .. } => return Err("a second response head".to_owned()),
            }
        }
    })
}

const PATIENT: Patience = Patience { notice: Duration::from_millis(200), limit: Duration::from_secs(20) };

#[test]
fn a_request_waits_for_a_slow_start_and_through_a_restart() {
    let route = "app-backend:992";
    let server = "await new Promise((done) => setTimeout(done, 1500))\nexport default {\n  fetch: () => new Response('up'),\n  shutdown: () => new Promise((done) => setTimeout(done, 800)),\n}\n";
    let scratch = launched(route, "slow", server);
    let began = Instant::now();
    assert_eq!(asked(route, "/", PATIENT), Ok((200, "up".into())));
    assert!(began.elapsed() >= Duration::from_millis(1400), "answered after {:?}", began.elapsed());
    Route::running(route).unwrap().stop();
    let waiting = std::thread::spawn(move || asked(route, "/again", PATIENT));
    std::thread::sleep(Duration::from_millis(300));
    assert!(Route::running(route).is_some(), "the backend was not shutting down any more");
    assert!(!waiting.is_finished(), "a request failed while the backend shut down: {:?}", waiting.join());
    stopped(route);
    std::thread::sleep(Duration::from_millis(300));
    assert!(!waiting.is_finished(), "a request failed while the backend restarted: {:?}", waiting.join());
    launch(route, "slow", &scratch);
    assert_eq!(waiting.join().unwrap(), Ok((200, "up".into())));
    stopped(route);
    forget(route);
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn a_backend_that_exits_while_starting_fails_its_requests_with_the_reason() {
    let route = "app-backend:993";
    let server = "import { exit } from 'acde:backend'\nsetTimeout(() => exit(4), 300)\nawait new Promise(() => {})\nexport default { fetch: () => new Response('never') }\n";
    let scratch = launched(route, "early", server);
    let waiting = std::thread::spawn(move || asked(route, "/", PATIENT));
    let until = Instant::now() + Duration::from_secs(5);
    while Route::running(route).is_some() {
        assert!(Instant::now() < until, "backend did not exit");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!waiting.is_finished(), "a request failed before the launcher gave up: {:?}", waiting.join());
    let began = Instant::now();
    forget(route);
    assert_eq!(waiting.join().unwrap(), Err("the application backend exited with code 4 and is not started again".into()));
    assert!(began.elapsed() < Duration::from_secs(1));
    assert_eq!(asked(route, "/", PATIENT), Err("the application backend is not running".into()));
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn a_backend_that_never_becomes_ready_fails_its_requests_at_the_limit() {
    let route = "app-backend:994";
    let scratch = launched(route, "stuck", "await new Promise(() => {})\nexport default { fetch: () => new Response('never') }\n");
    let began = Instant::now();
    let patience = Patience { notice: Duration::from_millis(100), limit: Duration::from_secs(1) };
    assert_eq!(asked(route, "/", patience), Err("the application backend did not become ready in 1 s".into()));
    assert!(began.elapsed() >= Duration::from_secs(1) && began.elapsed() < Duration::from_secs(3), "{:?}", began.elapsed());
    stopped(route);
    forget(route);
    fs::remove_dir_all(scratch).unwrap();
}

fn fetched(route: &str, path: &str) -> (Option<u16>, String, Option<String>) {
    let (send, receive) = std::sync::mpsc::channel();
    let client = FetchClient::default();
    client
        .request(
            Dial::App { app: route.into(), port: PORT },
            "GET".into(),
            path.into(),
            vec![],
            None,
            Arc::new(move |event, done| {
                let sent = send.send(event).is_ok();
                _ = done.send(());
                sent
            }),
        )
        .unwrap();
    let (mut status, mut body) = (None, Vec::new());
    loop {
        match receive.recv_timeout(Duration::from_secs(15)).unwrap() {
            FetchEvent::Head { status: got, .. } => status = Some(got),
            FetchEvent::Chunk(chunk) => body.extend_from_slice(&chunk),
            FetchEvent::End => return (status, String::from_utf8_lossy(&body).into_owned(), None),
            FetchEvent::Error(message) => return (status, String::from_utf8_lossy(&body).into_owned(), Some(message)),
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn a_backend_that_ends_before_or_while_it_answers_is_named_with_how_it_ended() {
    let route = "app-backend:995";
    let server = r#"import { exit } from 'acde:backend'
export default {
  fetch(request) {
    const path = new URL(request.url).pathname
    if (path === '/before') {
      setTimeout(() => exit(3), 100)
      return new Promise(() => {})
    }
    if (path === '/during') {
      return new Response(new ReadableStream({ start(controller) {
        controller.enqueue(new TextEncoder().encode('part'))
        setTimeout(() => exit(5), 100)
      } }))
    }
    return new Response(new ReadableStream({ start(controller) {
      controller.enqueue(new TextEncoder().encode('part'))
      setTimeout(() => controller.error(new Error('broken on purpose')), 100)
    } }))
  },
}
"#;
    let scratch = launched(route, "ends", server);
    assert_eq!(
        fetched(route, "/broken"),
        (Some(200), "part".into(), Some("the application backend failed (its log has the error) in the middle of its response".into()))
    );
    assert_eq!(fetched(route, "/before"), (None, String::new(), Some("the application backend exited with code 3 before it answered".into())));
    stopped(route);
    launch(route, "ends", &scratch);
    assert_eq!(fetched(route, "/during"), (Some(200), "part".into(), Some("the application backend exited with code 5 in the middle of its response".into())));
    stopped(route);
    forget(route);
    fs::remove_dir_all(scratch).unwrap();
}

struct Producer {
    taken: Arc<AtomicU32>,
    done: std::thread::JoinHandle<bool>,
}

fn produce(pieces: usize, size: usize) -> (Upload, Producer) {
    let (sender, received) = crate::runtime::pieces();
    let taken = Arc::new(AtomicU32::new(0));
    let counted = Arc::clone(&taken);
    let done = std::thread::spawn(move || {
        for index in 0..pieces {
            let counted = Arc::clone(&counted);
            let piece = crate::runtime::Piece {
                bytes: ntex::util::Bytes::from(vec![index as u8; size]),
                taken: Box::new(move || _ = counted.fetch_add(1, Ordering::SeqCst)),
            };
            if sender.send_blocking(crate::runtime::Sent::Piece(piece)).is_err() {
                return false;
            }
        }
        sender.send_blocking(crate::runtime::Sent::End).is_ok()
    });
    (Upload::Stream { size: Some((pieces * size) as u64), pieces: received }, Producer { taken, done })
}

#[test]
fn a_streamed_body_reaches_the_backend_only_as_fast_as_it_reads() {
    let route = "app-backend:996";
    let server = r#"export default {
  async fetch(request) {
    const path = new URL(request.url).pathname
    if (path === '/ignore') return new Response('not yours', { status: 401 })
    const reader = request.body.getReader()
    let total = 0, pieces = 0
    for (;;) {
      const part = await reader.read()
      if (part.done) break
      total += part.value.length
      if (++pieces === 1) await new Promise((done) => setTimeout(done, 600))
    }
    return Response.json({ total, length: request.headers.get('content-length') })
  },
}
"#;
    let scratch = launched(route, "uploads", server);
    let (body, producer) = produce(32, 256 * 1024);
    let taken = Arc::clone(&producer.taken);
    let watching = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        taken.load(Ordering::SeqCst)
    });
    let answer = exchanged(route, "POST", "/count", Some(body), PATIENT);
    let while_waiting = watching.join().unwrap();
    assert!((1..=3).contains(&while_waiting), "{while_waiting} pieces were taken while the backend read none");
    assert_eq!(answer, Ok((200, format!(r#"{{"total":{},"length":"{}"}}"#, 32 * 256 * 1024, 32 * 256 * 1024))));
    assert!(producer.done.join().unwrap());
    assert_eq!(producer.taken.load(Ordering::SeqCst), 32);

    let (body, producer) = produce(4096, 256 * 1024);
    assert_eq!(exchanged(route, "POST", "/ignore", Some(body), PATIENT), Ok((401, "not yours".into())));
    assert!(!producer.done.join().unwrap(), "the producer was not told the body is no longer wanted");
    assert!(producer.taken.load(Ordering::SeqCst) < 8);
    stopped(route);
    forget(route);
    fs::remove_dir_all(scratch).unwrap();
}
