use super::*;
use crate::runtime::{Dial, FetchClient, FetchEvent};
use std::fs;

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
            let run = a.eval_code(
                "(host) => host.startAppBackend(host.options, () => {}, () => {})",
                j8::frame::CodeKind::Script,
            ).unwrap();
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
                body.map(Into::into),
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
    if let Some(endpoint) = lock(&RUNNING).get("app-backend:991").cloned() {
        endpoint.stop();
    }
    let until = Instant::now() + Duration::from_secs(5);
    while lock(&RUNNING).contains_key("app-backend:991") {
        assert!(Instant::now() < until, "backend did not stop");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(fs::read_to_string(data.join("shutdown")).unwrap(), "true");
    fs::remove_dir_all(scratch).unwrap();
}
