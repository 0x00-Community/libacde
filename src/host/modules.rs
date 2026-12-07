pub trait Loader {
    fn resolve(&self, specifier: &str, referrer: &str) -> Result<String, String>;
    fn load(&self, url: &str) -> Result<String, String>;
}

pub fn url_like(specifier: &str) -> bool {
    specifier.starts_with("./") || specifier.starts_with("../") || specifier.starts_with('/') || url::Url::parse(specifier).is_ok()
}

const UNALIASED: [&str; 9] = ["http", "https", "ws", "wss", "file", "data", "blob", "javascript", "acde"];

#[derive(Default)]
pub(crate) struct UrlAliases(Vec<(String, String)>);

impl UrlAliases {
    pub(crate) fn add(&mut self, from: &str, to: &str, origin: &str) -> Result<(), String> {
        let scheme = from.split_once("://").map(|(scheme, _)| scheme.to_ascii_lowercase());
        let Some(scheme) = scheme
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)) && s.starts_with(|c: char| c.is_ascii_alphabetic()))
        else {
            return Err(format!("alias: {from} does not start with <scheme>://"));
        };
        if UNALIASED.contains(&scheme.as_str()) {
            return Err(format!("alias: {scheme}: URLs are not the app's own to alias"));
        }
        if !to.starts_with(&format!("{origin}/")) {
            return Err(format!("alias: {to} is not a URL of this page's origin ({origin})"));
        }
        self.0.retain(|(current, _)| !current.eq_ignore_ascii_case(from));
        self.0.push((from.to_owned(), to.to_owned()));
        Ok(())
    }

    pub(crate) fn list(&self) -> Vec<(String, String)> {
        self.0.clone()
    }

    pub(crate) fn find(&self, url: &str) -> Option<String> {
        self.0.iter()
            .filter(|(from, _)| url.get(..from.len()).is_some_and(|prefix| prefix.eq_ignore_ascii_case(from)))
            .max_by_key(|(from, _)| from.len())
            .map(|(from, to)| format!("{to}{}", &url[from.len()..]))
    }
}

pub(crate) fn refusal(message: &str) -> (&'static str, u32) {
    if message.contains("no longer running") { ("service_not_running", 503) } else { ("forbidden", 403) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_refused_acde_module_is_forbidden_unless_its_service_stopped() {
        assert_eq!(super::refusal("libacde: 'acde:network' is not given to page.js (the capabilities in its manifest)"), ("forbidden", 403));
        assert_eq!(super::refusal("acde:desks: the service that provided it is no longer running"), ("service_not_running", 503));
    }

    #[test]
    fn an_alias_serves_an_app_scheme_from_the_page_origin_and_refuses_the_web_schemes() {
        let mut aliases = super::UrlAliases::default();
        let origin = "http://acde.local";
        let page = "http://acde.local/__acde_electron/protocol/vscode-file/~";
        aliases.add("vscode-file://", page, origin).unwrap();
        assert_eq!(
            aliases.find("vscode-file://vscode-app/out/a.js").as_deref(),
            Some("http://acde.local/__acde_electron/protocol/vscode-file/~vscode-app/out/a.js")
        );
        assert_eq!(aliases.find("VSCODE-FILE://vscode-app/x").as_deref(), Some("http://acde.local/__acde_electron/protocol/vscode-file/~vscode-app/x"));
        aliases.add("vscode-file://vscode-app/special/", "http://acde.local/special/", origin).unwrap();
        assert_eq!(aliases.find("vscode-file://vscode-app/special/b.js").as_deref(), Some("http://acde.local/special/b.js"), "the longest prefix wins");
        assert_eq!(aliases.find("http://acde.local/a.js"), None);
        for from in ["http://", "https://x/", "file:///", "acde://", "blob:", "nothing", "1x://"] {
            assert!(aliases.add(from, page, origin).is_err(), "{from}");
        }
        assert!(aliases.add("app://", "https://example.com/", origin).is_err(), "only to the page's own origin");
    }
}
