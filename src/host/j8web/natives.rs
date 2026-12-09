use std::time::{Instant, SystemTime, UNIX_EPOCH};

use j8::frame::{CodeKind, Error, ErrorKind, Scope, Value};
use j8::{Bytes, Json};

#[derive(serde::Deserialize)]
struct Resource {
    prefix: String,
    #[serde(default)]
    dirs: Vec<String>,
}

#[derive(serde::Deserialize)]
struct Look {
    #[serde(default)]
    resources: Vec<Resource>,
    #[serde(default)]
    dark: bool,
}

thread_local! {
    static STARTED: (Instant, f64) = (Instant::now(), SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0));
}

pub(crate) struct HostNatives;

#[j8::object("host")]
impl HostNatives {
    fn init<'scope>(a: &mut Scope<'scope, '_>) -> Result<Json<serde_json::Value>, Error> {
        let init = super::with_start(|start| serde_json::from_str(&start.init)).ok_or_else(|| a.throw(ErrorKind::Error, "init: no start"))?;
        init.map(Json).map_err(|e| a.throw(ErrorKind::Error, &format!("init: {e}")))
    }

    fn env() -> Json<serde_json::Map<String, serde_json::Value>> {
        let env = super::with_start(|start| start.env.iter().map(|(key, value)| (key.clone(), value.clone().into())).collect()).unwrap_or_default();
        Json(env)
    }

    fn create_document<'scope>(a: &mut Scope<'scope, '_>, width: f64, height: f64, scale: f64, look: Json<Look>) -> Result<(), Error> {
        let resources = look.0.resources.into_iter().map(|r| crate::render::Resource { prefix: r.prefix, dirs: r.dirs }).collect();
        super::dom::create(width.max(1.0) as u32, height.max(1.0) as u32, scale as f32, resources, look.0.dark).map_err(|e| a.throw(ErrorKind::Error, &e))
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
            log::log!(target: &target, level, "{text}");
        }
    }

    fn inspected() -> bool {
        crate::host::inspector::j8side::inspected()
    }

    fn log_enabled(level: f64, target: String) -> bool {
        crate::host::host::log_level(level).is_some_and(|level| log::log_enabled!(target: &target, level))
    }

    fn add_url_alias(a: &mut Scope<'_, '_>, from: String, to: String, origin: String) -> Result<(), Error> {
        super::modules::add_url_alias(&from, &to, &origin).map_err(|message| a.throw(ErrorKind::Type, &message))
    }

    fn url_alias(url: String) -> Option<String> {
        super::modules::url_alias(&url)
    }

    fn url_aliases() -> Json<Vec<(String, String)>> {
        Json(super::modules::url_aliases())
    }

    fn read_asset(url: String) -> Option<Bytes> {
        let url = super::modules::url_alias(&url).unwrap_or(url);
        crate::host::dom::read_asset(&url).map(Bytes)
    }

    fn read_source_map(url: String) -> Option<Bytes> {
        crate::host::dom::read_source_map(&url).map(Bytes)
    }

    fn parse_url(input: String, base: Option<String>) -> Json<serde_json::Value> {
        let fields = crate::host::host::url_fields(&input, base.as_deref());
        Json(
            fields.map_or(serde_json::Value::Null, |fields| {
                fields.into_iter().map(|(name, value)| (name.to_owned(), serde_json::Value::String(value))).collect()
            }),
        )
    }

    fn encode_utf8(text: String) -> Bytes {
        Bytes(text.into_bytes())
    }

    fn random(len: f64) -> Bytes {
        let mut bytes = vec![0u8; if len.is_finite() && len > 0.0 { len as usize } else { 0 }];
        _ = getrandom::fill(&mut bytes);
        Bytes(bytes)
    }

    fn run_script<'scope>(a: &mut Scope<'scope, '_>, source: String, url: String) -> Result<Value<'scope>, Error> {
        let named = if url.is_empty() || source.contains("//# sourceURL=") { source } else { format!("{source}\n//# sourceURL={url}") };
        a.eval_code(&named, CodeKind::Script)
    }

    fn module_source(url: String, source: String) {
        super::modules::define(url, source);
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
