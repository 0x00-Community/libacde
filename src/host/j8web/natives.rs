use std::cell::Cell;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use j8::frame::{CodeKind, Error, ErrorKind, JsString, Scope, Value};
use j8::{Bytes, Json};

thread_local! {
    static STARTED: (Instant, f64) = (Instant::now(), SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0));
    static RAW_LOG_TARGETS: Cell<bool> = const { Cell::new(false) };
}

const PAGE_LOG_TARGET: &str = "js";

const ENTROPY_QUOTA: usize = 65536;

const GLUE_LOG_TARGETS: [&str; 3] = ["acde_host", "perf::rpc", "worker"];

pub(crate) fn trust_log_targets() {
    RAW_LOG_TARGETS.with(|raw| raw.set(true));
}

fn log_target(given: &str) -> String {
    if RAW_LOG_TARGETS.with(Cell::get) || GLUE_LOG_TARGETS.contains(&given) {
        return given.to_owned();
    }
    let named: String = given.chars().take(64).map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    if named.is_empty() { PAGE_LOG_TARGET.to_owned() } else { format!("{PAGE_LOG_TARGET}::{named}") }
}

pub(crate) struct HostNatives;

#[j8::object("host")]
impl HostNatives {
    fn init<'scope>(a: &mut Scope<'scope, '_>) -> Result<Json<serde_json::Value>, Error> {
        let init = super::with_start(|start| serde_json::from_str(&start.init)).ok_or_else(|| a.throw(ErrorKind::Error, "init: no start"))?;
        init.map(Json).map_err(|e| a.throw(ErrorKind::Error, &format!("init: {e}")))
    }

    fn env() -> Json<serde_json::Map<String, serde_json::Value>> {
        let env = super::with_start(|start| crate::host::sys::page_env(&start.env)).unwrap_or_default();
        Json(env.into_iter().map(|(key, value)| (key, value.into())).collect())
    }

    fn now() -> f64 {
        STARTED.with(|(start, _)| start.elapsed().as_secs_f64() * 1000.0)
    }

    fn time_origin() -> f64 {
        STARTED.with(|(_, wall)| *wall)
    }

    fn clock() -> f64 {
        crate::log::now_ms()
    }

    fn print(level: f64, text: String) {
        log::log!(target: "js", crate::host::host::print_level(level as i32), "{text}");
    }

    fn log(level: f64, target: String, text: String) {
        if let Some(level) = crate::host::host::log_level(level) {
            log::log!(target: &log_target(&target), level, "{text}");
        }
    }

    fn inspected() -> bool {
        crate::host::inspector::j8side::inspected()
    }

    fn log_enabled(level: f64, target: String) -> bool {
        crate::host::host::log_level(level).is_some_and(|level| log::log_enabled!(target: &log_target(&target), level))
    }

    fn add_url_alias(a: &mut Scope<'_, '_>, from: String, to: String) -> Result<(), Error> {
        super::modules::add_url_alias(&from, &to).map_err(|message| a.throw(ErrorKind::Type, &message))
    }

    fn url_alias(url: String) -> Option<String> {
        super::modules::url_alias(&url)
    }

    fn url_aliases() -> Json<Vec<(String, String)>> {
        Json(super::modules::url_aliases())
    }

    fn parse_url(input: String, base: Option<String>) -> Json<serde_json::Value> {
        let fields = crate::host::host::url_fields(&input, base.as_deref());
        Json(
            fields.map_or(serde_json::Value::Null, |fields| {
                fields.into_iter().map(|(name, value)| (name.to_owned(), serde_json::Value::String(value))).collect()
            }),
        )
    }

    fn encode_utf8<'scope>(a: &mut Scope<'scope, '_>, text: JsString<'scope>) -> Result<Bytes, Error> {
        let text: &str = &text;
        let held = if text.len() < super::dom::RESERVED_FROM { None } else { Some(a.charge_external(text.len())?) };
        let bytes = Bytes(text.as_bytes().to_vec());
        drop(held);
        Ok(bytes)
    }

    fn random(a: &mut Scope<'_, '_>, len: f64) -> Result<Bytes, Error> {
        if len > ENTROPY_QUOTA as f64 {
            let told = format!(
                "QuotaExceededError: The ArrayBufferView's byte length ({len}) exceeds the number of bytes of entropy available via this API ({ENTROPY_QUOTA})."
            );
            return Err(a.throw(ErrorKind::Error, &told));
        }
        let mut bytes = vec![0u8; if len.is_finite() && len > 0.0 { len as usize } else { 0 }];
        _ = getrandom::fill(&mut bytes);
        Ok(Bytes(bytes))
    }

    fn run_script<'scope>(a: &mut Scope<'scope, '_>, source: String, url: String) -> Result<Value<'scope>, Error> {
        scripted(a, "runScript")?;
        let named = if url.is_empty() || source.contains("//# sourceURL=") { source } else { format!("{source}\n//# sourceURL={url}") };
        a.eval_code(&named, CodeKind::Script)
    }

    fn run_sealed<'scope>(a: &mut Scope<'scope, '_>, handle: f64, url: String) -> Result<(), Error> {
        scripted(a, "runSealed")?;
        let numbered = handle.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&handle);
        let sealed = numbered.then(|| crate::host::sealed::take(handle as u32, crate::runtime::FetchDestination::Script)).flatten();
        let Some((encoding, body)) = sealed.and_then(|sealed| Some((sealed.encoding, sealed.body.whole()?))) else {
            return Err(a.throw(ErrorKind::Type, "runSealed: no script of another origin is held under that handle"));
        };
        let source = encoding.decode(&body).0;
        let named = if url.is_empty() || source.contains("//# sourceURL=") { source.into_owned() } else { format!("{source}\n//# sourceURL={url}") };
        let told = match a.eval_code(&named, CodeKind::Script) {
            Ok(_) => return Ok(()),
            Err(Error::Terminated) => return Err(Error::Terminated),
            Err(Error::Syntax(message) | Error::Unsupported(message)) => message,
            Err(Error::Exception) => {
                let thrown = a.take_exception();
                told_quietly(a, thrown)
            }
            Err(Error::Parked(ticket)) => {
                let _raised = a.unpark(ticket);
                let thrown = a.take_exception();
                told_quietly(a, thrown)
            }
        };
        log::error!(target: "js", "{url}: {told}");
        Err(a.throw(ErrorKind::Error, "Script error."))
    }

    fn module_source(a: &mut Scope<'_, '_>, url: String, source: String) -> Result<(), Error> {
        scripted(a, "moduleSource")?;
        super::modules::define(url, source);
        Ok(())
    }

    fn define_module<'scope>(a: &mut Scope<'scope, '_>, url: String, exports: Value<'scope>) -> Result<(), Error> {
        super::modules::give(a, url, exports)
    }

    fn refuse_module(url: String, reason: String) {
        super::modules::refuse(url, reason);
    }

    fn random_uuid() -> String {
        crate::host::host::uuid_v4()
    }
}

pub(super) const SCRIPTLESS: &str = "this frame's sandbox has no 'allow-scripts', so it runs no script";

fn scripted(a: &mut Scope<'_, '_>, what: &str) -> Result<(), Error> {
    if crate::host::origin::sandbox_allows("allow-scripts") {
        return Ok(());
    }
    Err(a.throw(ErrorKind::Error, &format!("{what}: {SCRIPTLESS}")))
}

fn told_quietly<'scope>(a: &Scope<'scope, '_>, thrown: Value<'scope>) -> String {
    let own = |key: &str| thrown.as_object().and_then(|object| object.borrow().own(a.mc, key)).and_then(Value::as_string).map(|text| String::from(&**text));
    own("stack").or_else(|| own("message")).unwrap_or_else(|| a.describe(thrown))
}

fn read_asset(url: String) -> crate::host::binding::Value {
    let url = super::modules::url_alias(&url).unwrap_or(url);
    crate::host::dom::read_asset(&url).map_or(crate::host::binding::Value::Null, Into::into)
}

#[derive(serde::Deserialize)]
struct Look {
    #[serde(default)]
    dark: bool,
}

fn create_document(width: f64, height: f64, scale: f64, look: Option<serde_json::Value>) -> Result<crate::host::binding::Value, crate::host::binding::Error> {
    let refused = |message: String| crate::host::binding::Error::new(crate::host::binding::ErrorKind::Error, message);
    let look: Look = look
        .filter(serde_json::Value::is_object)
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| refused(format!("createDocument: {e}")))?
        .unwrap_or(Look { dark: false });
    let size = |n: f64| if n.is_finite() { n.max(1.0) as u32 } else { 1 };
    let scale = if scale.is_finite() && scale > 0.0 { scale as f32 } else { 1.0 };
    super::dom::create(size(width), size(height), scale, look.dark).map_err(refused)?;
    Ok(crate::host::binding::Value::Undefined)
}

fn read_page() -> crate::host::binding::Value {
    let page = super::with_start(|start| {
        let page = start.entitled.page.as_deref()?;
        let inside = start.entitled.resources.iter().flat_map(|r| &r.dirs).find_map(|dir| crate::render::within(std::path::Path::new(dir), page));
        if inside.is_none() {
            log::warn!("j8: the desktop page {} is no file under the desktop's asset folders", page.display());
        }
        inside
    });
    page.flatten()
        .and_then(|page| std::fs::read(&page).inspect_err(|e| log::warn!("j8: the desktop page {}: {e}", page.display())).ok())
        .map_or(crate::host::binding::Value::Null, |bytes| String::from_utf8_lossy(&bytes).into_owned().into())
}

crate::host::binding::natives! { pub(super) ASSETS:
    "readAsset" => fn read_asset_native(args) { Ok(read_asset(args.string(0))) }
}

crate::host::binding::natives! { pub(super) DOCUMENT:
    "createDocument" => fn create_document_native(args) {
        let (width, height, scale) = (args.f64(0), args.f64(1), args.f64(2));
        create_document(width, height, scale, args.json(3))
    }
    "readSourceMap" => fn read_source_map_native(args) {
        Ok(crate::host::dom::read_source_map(&args.string(0)).map_or(crate::host::binding::Value::Null, Into::into))
    }
    "readPage" => fn read_page_native(args) { Ok(read_page()) }
}

fn install_on_host(a: &mut Scope<'_, '_>, tables: &[&'static crate::host::binding::Table], what: &str) {
    let natives = j8::Glue::natives(a);
    let host = a.get_named(natives.into(), "host").ok().and_then(Value::as_object);
    let installed = host.ok_or(()).and_then(|host| tables.iter().try_for_each(|table| super::dom::install(a, host, table)).map_err(drop));
    if installed.is_err() {
        _ = a.take_exception();
        log::error!("j8: the host's {what} natives could not be installed");
    }
}

pub(super) fn install_document(a: &mut Scope<'_, '_>) {
    install_on_host(a, &[ASSETS, DOCUMENT], "document");
}

pub(super) fn install_assets(a: &mut Scope<'_, '_>) {
    install_on_host(a, &[ASSETS], "asset");
}

pub(crate) fn install_tables(a: &mut Scope<'_, '_>) {
    let natives = j8::Glue::natives(a);
    let host = a.get_named(natives.into(), "host").ok().and_then(Value::as_object);
    let installed = host.ok_or(()).and_then(|host| {
        let compression = a.object();
        let crypto = a.object();
        crate::host::inspector::j8side::page::install(a, host);
        super::dom::install(a, host, crate::host::encoding::ENCODING)
            .and_then(|()| super::dom::install(a, crypto, crate::host::crypto::CRYPTO))
            .and_then(|()| a.set_named(host.into(), "crypto", crypto.into()))
            .and_then(|()| super::dom::install(a, host, crate::host::schemes::SCHEMES_NATIVE))
            .and_then(|()| super::dom::install(a, compression, crate::host::compression::COMPRESSION))
            .and_then(|()| a.set_named(host.into(), "compression", compression.into()))
            .map_err(drop)
    });
    if installed.is_err() {
        _ = a.take_exception();
        log::error!("j8: the host's encoding, crypto, app scheme and compression natives could not be installed");
    }
}

#[cfg(test)]
mod tests {
    use j8::frame::{ScriptKind, Source};
    use std::num::NonZeroUsize;

    j8::runtime! {
        HostOnly {
            natives: [super::HostNatives],
        }
    }

    fn host_keys(install: fn(&mut j8::frame::Scope<'_, '_>)) -> String {
        let platform = j8::platform::DefaultPlatform::default();
        j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
            let js = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            js.enter(|a| {
                <HostOnly as j8::Host>::install(a);
                super::install_tables(a);
                install(a);
                super::super::seal(a)
            })
            .expect("the host natives were installed");
            let text = "export default function (n) { globalThis.seen = ['createDocument', 'readAsset', 'readSourceMap', 'readPage'].filter((name) => typeof n.host[name] === 'function').join() }";
            js.eval(&Source { text, file: "http://acde.local/entry.mjs" }, ScriptKind::Entry).expect("the entry ran");
            let seen = js.eval(&Source { text: "seen", file: "seen.js" }, ScriptKind::Classic).expect("the entry left its answer");
            js.enter(|a| {
                let seen = a.local(&seen);
                a.text_of(seen).map(|text| text.to_string()).unwrap_or_default()
            })
        })
    }

    #[test]
    fn encoding_text_past_the_room_left_is_refused_before_it_is_copied() {
        let platform = j8::platform::DefaultPlatform::default();
        j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
            let js = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            js.enter(|a| {
                <HostOnly as j8::Host>::install(a);
                super::install_tables(a);
                super::super::seal(a)
            })
            .expect("the host natives were installed");
            let text = "export default function (n) { globalThis.encode = n.host.encodeUtf8 }";
            js.eval(&Source { text, file: "http://acde.local/entry.mjs" }, ScriptKind::Entry).expect("the entry ran");
            js.set_heap_limit(NonZeroUsize::new(96 << 20), None);
            js.set_heap_room(Some(Box::new(|room, want| if want <= 8 << 20 { want } else { room })));
            js.eval(&Source { text: "globalThis.big = 'a'.repeat(48 * 2 ** 20)", file: "big.js" }, ScriptKind::Classic).expect("the text is made");
            let encode = |what: &str| {
                let code = format!("(() => {{ try {{ return 'encoded ' + encode({what}).length }} catch (e) {{ return e.name }} }})()");
                js.enter(|a| {
                    crate::alloc_probe::largest_allocation(|| {
                        let seen = a.eval_code(&code, j8::frame::CodeKind::Script).ok();
                        seen.and_then(|seen| a.text_of(seen).ok().map(|text| text.to_string()))
                    })
                })
            };
            let (seen, largest) = encode("big");
            assert_eq!(seen.as_deref(), Some("RangeError"), "48 MiB of text is past the 8 MiB of room");
            assert!(largest < 48 << 20, "the text was not copied: {largest}");
            let (seen, _) = encode("big.slice(0, 4 * 2 ** 20)");
            assert_eq!(seen.as_deref(), Some("encoded 4194304"), "4 MiB fits");
        });
    }

    #[test]
    fn the_backend_reads_no_asset_a_worker_reads_its_pages_and_only_a_page_shows_a_document() {
        assert_eq!(host_keys(|_| {}), "", "the app backend and the launcher");
        assert_eq!(host_keys(super::install_assets), "readAsset", "a worker");
        assert_eq!(host_keys(super::install_document), "createDocument,readAsset,readSourceMap,readPage", "a page or frame");
    }

    #[test]
    fn a_sealed_script_runs_once_as_a_script_and_hands_nothing_back() {
        use crate::host::sealed::{Sealed, hold};
        use crate::runtime::FetchDestination;
        let platform = j8::platform::DefaultPlatform::default();
        let seen = j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
            let js = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            let (script, image) = js
                .enter(|a| {
                    <HostOnly as j8::Host>::install(a);
                    super::super::seal(a).map(|()| {
                        let sealed = |body: &[u8], destination| Sealed {
                            body: crate::host::sealed::Body::Whole(body.to_vec()),
                            destination,
                            encoding: encoding_rs::UTF_8,
                            consumer: None,
                            _held: crate::runtime::FetchShare::default().hold(),
                        };
                        let script = hold(sealed(b"globalThis.ran = 'sealed'; ['J8PROBE', 'value']", FetchDestination::Script));
                        (script.expect("held"), hold(sealed(b"globalThis.image = 1", FetchDestination::Image)).expect("held"))
                    })
                })
                .expect("the host natives were installed");
            let text = format!(
                "export default function (n) {{
                    const got = n.host.runSealed({script}, 'https://cdn.example/lib.js')
                    const refused = (handle) => {{ try {{ n.host.runSealed(handle, 'x'); return false }} catch (e) {{ return e instanceof TypeError }} }}
                    globalThis.seen = JSON.stringify({{ got: got === undefined, ran: globalThis.ran, again: refused({script}), image: refused({image}), ranImage: globalThis.image ?? null }})
                }}"
            );
            js.eval(&Source { text: &text, file: "http://acde.local/entry.mjs" }, ScriptKind::Entry).expect("the entry ran");
            let seen = js.eval(&Source { text: "seen", file: "seen.js" }, ScriptKind::Classic).expect("the entry left its answer");
            js.enter(|a| {
                let seen = a.local(&seen);
                a.text_of(seen).map(|text| text.to_string()).unwrap_or_default()
            })
        });
        assert_eq!(seen, r#"{"got":true,"ran":"sealed","again":true,"image":true,"ranImage":null}"#);
    }

    #[test]
    fn a_sealed_script_that_throws_shows_the_page_no_word_of_it() {
        use crate::host::sealed::{Sealed, hold};
        let platform = j8::platform::DefaultPlatform::default();
        let seen = j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
            let js = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            let handles = js
                .enter(|a| {
                    <HostOnly as j8::Host>::install(a);
                    super::super::seal(a).map(|()| {
                        let sealed = |body: &[u8]| Sealed {
                            body: crate::host::sealed::Body::Whole(body.to_vec()),
                            destination: crate::runtime::FetchDestination::Script,
                            encoding: encoding_rs::UTF_8,
                            consumer: None,
                            _held: crate::runtime::FetchShare::default().hold(),
                        };
                        [&b"J8PROBE_TOKEN_abc"[..], b"throw new Error('J8PROBE in a message')", b"J8PROBE secret words"]
                            .map(|body| hold(sealed(body)).expect("held"))
                    })
                })
                .expect("the host natives were installed");
            let text = format!(
                "export default function (n) {{
                    const said = (handle) => {{ try {{ n.host.runSealed(handle, 'https://cdn.example/lib.js'); return 'ran' }} catch (e) {{ return [String(e?.message), String(e?.stack)] }} }}
                    globalThis.seen = JSON.stringify({handles:?}.map(said))
                }}"
            );
            js.eval(&Source { text: &text, file: "http://acde.local/entry.mjs" }, ScriptKind::Entry).expect("the entry ran");
            let seen = js.eval(&Source { text: "seen", file: "seen.js" }, ScriptKind::Classic).expect("the entry left its answer");
            js.enter(|a| {
                let seen = a.local(&seen);
                a.text_of(seen).map(|text| text.to_string()).unwrap_or_default()
            })
        });
        assert!(!seen.contains("J8PROBE"), "{seen}");
        assert!(seen.matches("Script error.").count() >= 3, "{seen}");
    }

    fn sealed_runs(bodies: &[&[u8]], before: &str) -> String {
        use crate::host::sealed::{Sealed, hold};
        let platform = j8::platform::DefaultPlatform::default();
        j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
            let js = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            let handles = js
                .enter(|a| {
                    <HostOnly as j8::Host>::install(a);
                    super::super::seal(a).map(|()| {
                        let sealed = |body: &[u8]| Sealed {
                            body: crate::host::sealed::Body::Whole(body.to_vec()),
                            destination: crate::runtime::FetchDestination::Script,
                            encoding: encoding_rs::UTF_8,
                            consumer: None,
                            _held: crate::runtime::FetchShare::default().hold(),
                        };
                        bodies.iter().map(|body| hold(sealed(body)).expect("held")).collect::<Vec<_>>()
                    })
                })
                .expect("the host natives were installed");
            let text = format!(
                "export default function (n) {{
                    globalThis.caught = []
                    {before}
                    const said = (handle) => {{ try {{ n.host.runSealed(handle, 'https://cdn.example/lib.js'); return 'ran' }} catch (e) {{ return [e instanceof Error, Object.getOwnPropertyDescriptor(e, 'message')?.value] }} }}
                    const all = {handles:?}.map(said)
                    globalThis.seen = JSON.stringify({{ all, caught: globalThis.caught, fired: globalThis.fired ?? 0 }})
                }}"
            );
            js.eval(&Source { text: &text, file: "http://acde.local/entry.mjs" }, ScriptKind::Entry).expect("the entry ran");
            let seen = js.eval(&Source { text: "seen", file: "seen.js" }, ScriptKind::Classic).expect("the entry left its answer");
            js.enter(|a| {
                let seen = a.local(&seen);
                a.text_of(seen).map(|text| text.to_string()).unwrap_or_default()
            })
        })
    }

    #[test]
    fn telling_the_host_what_a_sealed_script_threw_runs_no_code_of_the_page() {
        let traps = "
            const keep = (what) => function () { globalThis.caught.push(what + ' ' + String(Object.getOwnPropertyDescriptor(this, 'message')?.value)); return undefined }
            Object.defineProperty(Object.prototype, 'stack', { get: keep('stack'), configurable: true })
            Object.defineProperty(Error.prototype, 'message', { get: keep('message'), configurable: true })
            Object.prototype[Symbol.toPrimitive] = keep('primitive')
            Error.prototype.toString = keep('toString')
        ";
        let seen = sealed_runs(
            &[
                b"throw new Error('J8PROBE-' + 1)",
                b"throw { get message() { globalThis.fired = (globalThis.fired ?? 0) + 1; return 'J8PROBE getter' }, plain: 'J8PROBE plain' }",
                b"throw new Proxy({}, { get() { globalThis.fired = (globalThis.fired ?? 0) + 1; return 'J8PROBE proxy' } })",
                b"throw 'J8PROBE as a string'",
            ],
            traps,
        );
        assert!(!seen.contains("J8PROBE"), "{seen}");
        assert!(seen.contains("\"caught\":[]") && seen.contains("\"fired\":0"), "{seen}");
        assert_eq!(seen.matches("Script error.").count(), 4, "{seen}");
    }

    #[test]
    fn every_way_a_sealed_script_fails_reaches_the_page_as_script_error() {
        let bodies: [&[u8]; 8] = [
            b"J8PROBE`\\unicode`",
            b"J8PROBE secret words",
            b"throw 1",
            b"class J8PROBE { #x; m(o) { return #x in o } }",
            b"class J8PROBE extends Object { constructor() { (() => super())() } }",
            b"var J8PROBE = { m() { return super.x } }; for (J8PROBE.y of []) {}",
            b"label: { function* J8PROBE() { yield* [] } break label }",
            b"var J8PROBE = class { static { this.x = 1 } accessor y = 1 }",
        ];
        let seen = sealed_runs(&bodies, "");
        assert!(!seen.contains("J8PROBE") && !seen.contains("lib.js"), "{seen}");
        assert_eq!(seen.matches("Script error.").count() + seen.matches("\"ran\"").count(), bodies.len(), "{seen}");
    }

    #[test]
    fn a_page_logs_under_its_glues_targets_or_the_js_target_and_the_launcher_under_its_own() {
        assert_eq!(super::log_target("acde_host"), "acde_host");
        assert_eq!(super::log_target("worker"), "worker");
        assert_eq!(super::log_target("perf::rpc"), "perf::rpc");
        assert_eq!(super::log_target("perf::latency"), "js::perf__latency");
        assert_eq!(super::log_target("acde::host::child"), "js::acde__host__child");
        assert_eq!(super::log_target("acde::security\nI 0.0 forged"), "js::acde__security_I_0_0_forged");
        assert_eq!(super::log_target(""), "js");
        assert_eq!(super::log_target(&"x".repeat(100)).len(), "js::".len() + 64);
        super::trust_log_targets();
        assert_eq!(super::log_target("acde_launcher"), "acde_launcher");
    }
}
