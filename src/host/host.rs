#[cfg(feature = "engine-v8")]
mod v8;
#[cfg(feature = "engine-v8")]
pub use self::v8::*;

pub(crate) fn print_level(level: i32) -> log::Level {
    match level {
        1 => log::Level::Warn,
        2 => log::Level::Error,
        3 => log::Level::Debug,
        _ => log::Level::Info,
    }
}

pub(crate) fn log_level(level: f64) -> Option<log::Level> {
    let level = match level as usize {
        1 => log::Level::Error,
        2 => log::Level::Warn,
        3 => log::Level::Info,
        4 => log::Level::Debug,
        5 => log::Level::Trace,
        _ => return None,
    };
    Some(level).filter(|l| *l <= log::max_level())
}

pub(crate) fn url_fields(input: &str, base: Option<&str>) -> Option<[(&'static str, String); 11]> {
    let url = match base {
        None => url::Url::parse(input),
        Some(base) => url::Url::parse(base).and_then(|base| base.join(input)),
    }
    .ok()?;
    let port = url.port().map(|p| p.to_string()).unwrap_or_default();
    let host = match url.port() {
        Some(port) => format!("{}:{port}", url.host_str().unwrap_or("")),
        None => url.host_str().unwrap_or("").to_owned(),
    };
    let search = url.query().filter(|q| !q.is_empty()).map(|q| format!("?{q}")).unwrap_or_default();
    let hash = url.fragment().filter(|f| !f.is_empty()).map(|f| format!("#{f}")).unwrap_or_default();
    Some([
        ("href", url.as_str().to_owned()),
        ("origin", crate::host::schemes::origin_of(&url).unwrap_or_else(|| url.origin().ascii_serialization())),
        ("protocol", format!("{}:", url.scheme())),
        ("username", url.username().to_owned()),
        ("password", url.password().unwrap_or("").to_owned()),
        ("host", host),
        ("hostname", url.host_str().unwrap_or("").to_owned()),
        ("port", port),
        ("pathname", url.path().to_owned()),
        ("search", search),
        ("hash", hash),
    ])
}

pub(crate) fn uuid_v4() -> String {
    let mut b = [0u8; 16];
    _ = getrandom::fill(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}
