use std::cell::RefCell;

use crate::host::binding::{Error, ErrorKind, Value};

/// the header that names the app scheme a request to the app's own backend is for; the runtime writes it, a page cannot
pub const SCHEME_HEADER: &str = "acde-scheme";
/// the header with the URL the page asked for (without its fragment), as it was: a handler sees exactly that URL, also when
/// it has no host (`safe-file:///Users/a.css`), which the Host header cannot say; the runtime writes it, a page cannot
pub const SCHEME_URL_HEADER: &str = "acde-scheme-url";

const RESERVED: [&str; 17] = [
    "http",
    "https",
    "ws",
    "wss",
    "ftp",
    "file",
    "data",
    "blob",
    "javascript",
    "about",
    "acde",
    "filesystem",
    "mailto",
    "tel",
    "chrome",
    "devtools",
    "view-source",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppScheme {
    pub name: String,
    pub standard: bool,
}

thread_local! {
    /// The schemes the app's backend serves in this thread's web (`acde:window` `serveScheme`, handed to the page at boot and to its workers).
    static SCHEMES: RefCell<Vec<AppScheme>> = const { RefCell::new(Vec::new()) };
}

/// Lets URLs of `name` be the app's: documents and every load of them go to the app's backend; a `standard` scheme's URLs have
/// an origin of their own (`<scheme>://<host>[:<port>]`), like http's.
pub fn register(name: &str, standard: bool) -> Result<(), String> {
    let name = name.to_ascii_lowercase();
    let valid = name.starts_with(|c: char| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "+.-".contains(c));
    if !valid {
        return Err(format!("{name}: not a URL scheme"));
    }
    if RESERVED.contains(&name.as_str()) {
        return Err(format!("{name}: URLs are the web's or the runtime's, not the app's own"));
    }
    SCHEMES.with(|s| {
        let mut s = s.borrow_mut();
        match s.iter_mut().find(|known| known.name == name) {
            Some(known) => known.standard |= standard,
            None => s.push(AppScheme { name, standard }),
        }
    });
    Ok(())
}

pub fn list() -> Vec<AppScheme> {
    SCHEMES.with(|s| s.borrow().clone())
}

pub fn clear() {
    SCHEMES.with(|s| s.borrow_mut().clear());
}

pub fn find(scheme: &str) -> Option<AppScheme> {
    SCHEMES.with(|s| s.borrow().iter().find(|known| known.name.eq_ignore_ascii_case(scheme)).cloned())
}

pub fn is_app_url(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| find(scheme).is_some())
}

/// The origin of `url` when it is a URL of a standard app scheme (or a blob: URL made by one): its scheme, host and port.
pub fn origin_of(url: &url::Url) -> Option<String> {
    if url.scheme() == "blob" {
        return url::Url::parse(url.path()).ok().and_then(|inner| origin_of(&inner));
    }
    let scheme = find(url.scheme()).filter(|s| s.standard)?;
    let host = url.host_str().filter(|h| !h.is_empty())?;
    Some(match url.port() {
        Some(port) => format!("{}://{host}:{port}", scheme.name),
        None => format!("{}://{host}", scheme.name),
    })
}

/// A request to the app's own backend for `target`: `/path` (one of the app's paths) or an absolute URL of an app scheme. Gives the
/// request target and the headers the backend gets: the runtime's `acde-scheme` (and the URL's host) for a scheme URL, and no
/// `acde-scheme` a page wrote.
pub fn backend_request(target: &str, mut headers: Vec<Vec<String>>) -> Result<(String, Vec<Vec<String>>), String> {
    headers.retain(|pair| !pair.first().is_some_and(|name| name.eq_ignore_ascii_case(SCHEME_HEADER) || name.eq_ignore_ascii_case(SCHEME_URL_HEADER)));
    if target.starts_with('/') || target.is_empty() {
        return Ok((target.to_owned(), headers));
    }
    let mut url = url::Url::parse(target).map_err(|e| format!("{target}: {e}"))?;
    let Some(scheme) = find(url.scheme()) else {
        return Err(format!("{target}: not a URL of the app's own"));
    };
    url.set_fragment(None);
    // a URL without a host (safe-file:///path) still makes an HTTP request, which needs a Host: the handler gets the URL itself
    let host = match (url.host_str().filter(|h| !h.is_empty()), url.port()) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        (Some(host), None) => host.to_owned(),
        (None, _) => "localhost".to_owned(),
    };
    let path = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_owned(),
    };
    let path = if path.starts_with('/') { path } else { format!("/{path}") };
    headers.retain(|pair| !pair.first().is_some_and(|name| name.eq_ignore_ascii_case("host")));
    headers.push(vec!["host".to_owned(), host]);
    headers.push(vec![SCHEME_HEADER.to_owned(), scheme.name]);
    headers.push(vec![SCHEME_URL_HEADER.to_owned(), url.to_string()]);
    Ok((path, headers))
}

crate::host::binding::natives! { pub(crate) SCHEMES_NATIVE:
    "addAppScheme" => fn add_app_scheme(args) {
        register(&args.string(0), args.bool(1)).map_err(|message| Error::new(ErrorKind::Type, message))?;
        Ok(Value::Undefined)
    }
    "appSchemes" => fn app_schemes(_args) {
        Ok(Value::Array(list().into_iter().map(|s| Value::Array(vec![Value::String(s.name), Value::Bool(s.standard)])).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_app_schemes_have_an_origin_and_their_requests_carry_the_scheme() {
        clear();
        assert!(register("http", true).is_err());
        assert!(register("ACDE", true).is_err());
        assert!(register("1x", true).is_err());
        register("app", true).unwrap();
        register("plain", false).unwrap();
        let url = |s: &str| url::Url::parse(s).unwrap();
        assert_eq!(origin_of(&url("app://obsidian.md/index.html")).as_deref(), Some("app://obsidian.md"));
        assert_eq!(origin_of(&url("APP://Obsidian.md:8080/x")).as_deref(), Some("app://Obsidian.md:8080"));
        assert_eq!(origin_of(&url("blob:app://obsidian.md/0000")).as_deref(), Some("app://obsidian.md"));
        assert_eq!(origin_of(&url("plain://x/y")), None, "a scheme that is not standard keeps an opaque origin");
        assert_eq!(origin_of(&url("other://x/y")), None);
        assert!(is_app_url("app://obsidian.md/"));
        assert!(!is_app_url("other://x/"));

        let page = vec![
            vec!["acde-scheme".to_owned(), "forged".to_owned()],
            vec!["Acde-Scheme-Url".to_owned(), "app://evil/".to_owned()],
            vec!["Host".to_owned(), "evil".to_owned()],
            vec!["accept".to_owned(), "*/*".to_owned()],
        ];
        let (path, headers) = backend_request("app://obsidian.md/i18n/en.json?v=1#x", page.clone()).unwrap();
        assert_eq!(path, "/i18n/en.json?v=1");
        assert_eq!(
            headers,
            vec![
                vec!["accept".to_owned(), "*/*".to_owned()],
                vec!["host".to_owned(), "obsidian.md".to_owned()],
                vec!["acde-scheme".to_owned(), "app".to_owned()],
                vec!["acde-scheme-url".to_owned(), "app://obsidian.md/i18n/en.json?v=1".to_owned()]
            ]
        );
        // a URL without a host (Zettlr's safe-file:///path): a valid Host, and the handler gets the URL as it was
        let (path, headers) = backend_request("plain:///Users/a%20b/custom.css", page.clone()).unwrap();
        assert_eq!(path, "/Users/a%20b/custom.css");
        assert!(headers.contains(&vec!["host".to_owned(), "localhost".to_owned()]), "{headers:?}");
        assert!(headers.contains(&vec!["acde-scheme-url".to_owned(), "plain:///Users/a%20b/custom.css".to_owned()]), "{headers:?}");
        let (path, headers) = backend_request("/__acde_electron/rpc", page.clone()).unwrap();
        assert_eq!(path, "/__acde_electron/rpc");
        assert!(!headers.iter().any(|h| h[0].eq_ignore_ascii_case("acde-scheme") || h[0].eq_ignore_ascii_case("acde-scheme-url")), "a page cannot name the scheme or its URL");
        assert!(backend_request("other://x/y", page.clone()).is_err(), "only the app's schemes reach its backend");
        assert!(backend_request("https://example.com/", page).is_err());
        clear();
    }
}
