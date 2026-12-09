use crate::host::origin::Origin;

type Directive<'a> = (String, Vec<&'a str>);

fn values<'a>(headers: &'a [(String, String)], name: &str) -> Option<Vec<&'a str>> {
    let mut found = headers.iter().filter(|(header, _)| header.eq_ignore_ascii_case(name)).peekable();
    found.peek()?;
    Some(found.flat_map(|(_, value)| value.split(',')).map(|value| value.trim_matches([' ', '\t'])).collect())
}

fn policy(serialized: &str) -> Vec<Directive<'_>> {
    let mut directives: Vec<Directive<'_>> = Vec::new();
    for token in serialized.split(';').map(|token| token.trim_matches(|c: char| c.is_ascii_whitespace())) {
        if token.is_empty() || !token.is_ascii() {
            continue;
        }
        let mut parts = token.split(|c: char| c.is_ascii_whitespace()).filter(|part| !part.is_empty());
        let Some(name) = parts.next().map(str::to_ascii_lowercase) else { continue };
        if directives.iter().any(|(known, _)| *known == name) {
            continue;
        }
        directives.push((name, parts.collect()));
    }
    directives
}

fn ancestor_lists<'a>(headers: &'a [(String, String)]) -> Vec<Vec<&'a str>> {
    values(headers, "content-security-policy")
        .unwrap_or_default()
        .into_iter()
        .filter_map(|serialized| policy(serialized).into_iter().find(|(name, _)| name == "frame-ancestors").map(|(_, sources)| sources))
        .collect()
}

fn scheme_part_matches(expression: &str, scheme: &str) -> bool {
    let (a, b) = (expression.to_ascii_lowercase(), scheme.to_ascii_lowercase());
    a == b || matches!((a.as_str(), b.as_str()), ("http", "https") | ("ws", "wss" | "http" | "https") | ("wss", "https"))
}

fn host_part_matches(pattern: &str, host: Option<url::Host<&str>>) -> bool {
    let Some(url::Host::Domain(host)) = host else { return false };
    let host = host.to_ascii_lowercase();
    if pattern == "*" {
        return true;
    }
    match pattern.strip_prefix('*') {
        Some(rest) if rest.starts_with('.') => host.ends_with(&rest.to_ascii_lowercase()),
        _ => pattern.eq_ignore_ascii_case(&host),
    }
}

fn port_part_matches(port: Option<&str>, url: &url::Url) -> bool {
    if port == Some("*") {
        return true;
    }
    let wanted = match port.map(str::parse::<u16>) {
        Some(Ok(port)) => Some(port),
        Some(Err(_)) => return false,
        None => None,
    };
    wanted == url.port() || (url.port().is_none() && wanted == url.port_or_known_default())
}

fn path_part_matches(expression: &str, path: &str) -> bool {
    if expression.is_empty() || (expression == "/" && path.is_empty()) {
        return true;
    }
    let prefix = expression.ends_with('/');
    let mut wanted: Vec<&str> = expression.split('/').collect();
    let given: Vec<&str> = path.split('/').collect();
    if wanted.len() > given.len() || (!prefix && wanted.len() != given.len()) {
        return false;
    }
    if prefix {
        wanted.pop();
    }
    let decoded = |segment: &str| percent_encoding::percent_decode_str(segment).collect::<Vec<u8>>();
    wanted.iter().zip(&given).all(|(a, b)| decoded(a) == decoded(b))
}

struct HostSource<'a> {
    scheme: Option<&'a str>,
    host: &'a str,
    port: Option<&'a str>,
    path: &'a str,
}

impl<'a> HostSource<'a> {
    fn parse(expression: &'a str) -> Option<Self> {
        let (scheme, rest) = match expression.split_once("://") {
            Some((scheme, rest)) => (Some(scheme), rest),
            None => (None, expression),
        };
        let (authority, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        };
        (!host.is_empty()).then_some(Self { scheme, host, port, path })
    }
}

fn same_origin_or_upgrade(url: &url::Url, own: &url::Url) -> bool {
    if url.origin() == own.origin() {
        return true;
    }
    let (scheme, own_scheme) = (url.scheme(), own.scheme());
    let hosts = url.host_str().is_some() && url.host_str() == own.host_str();
    let ports = url.port() == own.port() || (url.port().is_none() && own.port().is_none());
    hosts && ports && (matches!(scheme, "https" | "wss") || (own_scheme == "http" && matches!(scheme, "http" | "ws")))
}

fn expression_matches(expression: &str, url: &url::Url, own: &url::Url) -> bool {
    if expression == "*" {
        return matches!(url.scheme(), "http" | "https") || url.scheme() == own.scheme();
    }
    if expression.eq_ignore_ascii_case("'self'") {
        return url.scheme() != "blob" && same_origin_or_upgrade(url, own);
    }
    if expression.starts_with('\'') {
        return false;
    }
    if let Some(scheme) = expression.strip_suffix(':').filter(|scheme| !scheme.contains([':', '/'])) {
        return scheme_part_matches(scheme, url.scheme());
    }
    let Some(source) = HostSource::parse(expression) else { return false };
    if let Some(scheme) = source.scheme
        && !scheme_part_matches(scheme, url.scheme())
    {
        return false;
    }
    if url.host().is_none() || (source.scheme.is_none() && !scheme_part_matches(own.scheme(), url.scheme())) {
        return false;
    }
    host_part_matches(source.host, url.host()) && port_part_matches(source.port, url) && path_part_matches(source.path, url.path())
}

fn source_list_matches(sources: &[&str], ancestor: &Origin, own: &url::Url) -> bool {
    if sources.is_empty() || (sources.len() == 1 && sources[0].eq_ignore_ascii_case("'none'")) {
        return false;
    }
    let Some(url) = ancestor.tuple().and_then(|origin| url::Url::parse(origin).ok()) else { return false };
    sources.iter().any(|expression| expression_matches(expression, &url, own))
}

fn x_frame_options(headers: &[(String, String)], own: &url::Url, ancestors: &[Origin]) -> Result<(), String> {
    let mut options: Vec<String> = Vec::new();
    for value in values(headers, "x-frame-options").unwrap_or_default() {
        let value = value.to_ascii_lowercase();
        if !options.contains(&value) {
            options.push(value);
        }
    }
    if options.len() > 1 {
        return match options.iter().any(|value| matches!(value.as_str(), "deny" | "allowall" | "sameorigin")) {
            true => Err(format!("its X-Frame-Options ({}) contradicts itself", options.join(", "))),
            false => Ok(()),
        };
    }
    let own = Origin::of(own, &[]);
    match options.first().map(String::as_str) {
        Some("deny") => Err("its X-Frame-Options is DENY".to_owned()),
        Some("sameorigin") if ancestors.iter().any(|ancestor| ancestor.is_opaque() || *ancestor != own) => {
            Err("its X-Frame-Options is SAMEORIGIN and a page it would be framed in is of another origin".to_owned())
        }
        _ => Ok(()),
    }
}

pub(super) fn embeddable(headers: &[(String, String)], landed: &url::Url, ancestors: &[Origin]) -> Result<(), String> {
    if ancestors.is_empty() || !matches!(landed.scheme(), "http" | "https") {
        return Ok(());
    }
    let lists = ancestor_lists(headers);
    if lists.is_empty() {
        return x_frame_options(headers, landed, ancestors);
    }
    for sources in &lists {
        if let Some(ancestor) = ancestors.iter().find(|ancestor| !source_list_matches(sources, ancestor, landed)) {
            return Err(format!(
                "its Content-Security-Policy frame-ancestors ({}) does not list {}, a page it would be framed in",
                sources.join(" "),
                ancestor.serialized()
            ));
        }
    }
    Ok(())
}
