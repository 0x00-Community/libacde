use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::host::realm::realm_local;
use crate::runtime::AddressSpace as Space;

pub(crate) const HOME: &str = "http://acde.local";

const UNSET: u64 = 0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    Tuple(String),
    Opaque(u64),
}

impl Origin {
    pub(crate) fn opaque() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(UNSET + 1);
        Self::Opaque(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    pub(crate) fn home() -> Self {
        Self::Tuple(HOME.to_owned())
    }

    pub(crate) fn of_url(url: &str, standard: &[String]) -> Self {
        url::Url::parse(url).map_or_else(|_| Self::opaque(), |url| Self::of(&url, standard))
    }

    pub(crate) fn of(url: &url::Url, standard: &[String]) -> Self {
        match url.scheme() {
            "blob" => match url::Url::parse(url.path()) {
                Ok(inner) if inner.scheme() != "blob" => Self::of(&inner, standard),
                _ => Self::opaque(),
            },
            "http" | "https" | "ws" | "wss" | "ftp" => Self::Tuple(url.origin().ascii_serialization()),
            scheme if standard.iter().any(|known| known == scheme) => match url.host_str().filter(|host| !host.is_empty()) {
                Some(host) => Self::Tuple(match url.port() {
                    Some(port) => format!("{scheme}://{host}:{port}"),
                    None => format!("{scheme}://{host}"),
                }),
                None => Self::opaque(),
            },
            _ => Self::opaque(),
        }
    }

    pub(crate) fn serialized(&self) -> String {
        match self {
            Self::Tuple(origin) => origin.clone(),
            Self::Opaque(_) => "null".to_owned(),
        }
    }

    pub(crate) fn tuple(&self) -> Option<&str> {
        match self {
            Self::Tuple(origin) => Some(origin),
            Self::Opaque(_) => None,
        }
    }

    pub(crate) fn is_opaque(&self) -> bool {
        matches!(self, Self::Opaque(_))
    }

    pub(crate) fn matches_target(&self, target: &str, sender: &Origin) -> bool {
        match target {
            "*" => true,
            "/" => !self.is_opaque() && self == sender,
            given => self.tuple().is_some_and(|own| {
                let scheme = own.split_once("://").map(|(scheme, _)| scheme.to_owned()).into_iter().collect::<Vec<_>>();
                url::Url::parse(given).is_ok_and(|url| Self::of(&url, &scheme).tuple() == Some(own))
            }),
        }
    }
}

pub(crate) const SANDBOX_TOKENS: [&str; 12] = [
    "allow-downloads",
    "allow-forms",
    "allow-modals",
    "allow-orientation-lock",
    "allow-pointer-lock",
    "allow-popups",
    "allow-popups-to-escape-sandbox",
    "allow-presentation",
    "allow-same-origin",
    "allow-scripts",
    "allow-top-navigation",
    "allow-top-navigation-by-user-activation",
];

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) struct Sandbox(Vec<&'static str>);

impl Sandbox {
    pub(crate) fn parse<'a>(tokens: impl IntoIterator<Item = &'a str>) -> Self {
        let given: Vec<String> = tokens.into_iter().map(str::to_ascii_lowercase).collect();
        Self(SANDBOX_TOKENS.into_iter().filter(|token| given.iter().any(|g| g == token)).collect())
    }

    pub(crate) fn allows(&self, token: &str) -> bool {
        self.0.contains(&token)
    }

    pub(crate) fn tokens(&self) -> &[&'static str] {
        &self.0
    }

    pub(crate) fn within(given: Option<Self>, parent: Option<&Self>) -> Option<Self> {
        match (given, parent) {
            (None, None) => None,
            (None, Some(parent)) => Some(parent.clone()),
            (Some(given), None) => Some(given),
            (Some(given), Some(parent)) => Some(Self(given.0.into_iter().filter(|token| parent.allows(token)).collect())),
        }
    }
}

pub(crate) fn allows(sandbox: Option<&Sandbox>, token: &str) -> bool {
    sandbox.is_none_or(|sandbox| sandbox.allows(token))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Realm {
    origin: Origin,
    app_schemes: Vec<String>,
    sandbox: Option<Sandbox>,
    from_app: bool,
}

pub(crate) type Held = Arc<Mutex<Realm>>;

impl Realm {
    pub(crate) fn unset() -> Self {
        Self { origin: Origin::Opaque(UNSET), app_schemes: Vec::new(), sandbox: None, from_app: false }
    }

    pub(crate) fn window(init: &serde_json::Value) -> Self {
        let app_schemes = standard_schemes(init);
        let origin = match window_url(init) {
            None => Origin::home(),
            Some(url) if is_apps_window(init) => Origin::of_url(url, &app_schemes),
            Some(_) => Origin::opaque(),
        };
        let from_app = owned(&origin, &app_schemes);
        Self { origin, app_schemes, sandbox: None, from_app }
    }

    #[cfg(test)]
    pub(crate) fn at(url: &str) -> Self {
        let origin = Origin::of_url(url, &[]);
        let from_app = owned(&origin, &[]);
        Self { origin, app_schemes: Vec::new(), sandbox: None, from_app }
    }

    pub(crate) fn origin(&self) -> &Origin {
        &self.origin
    }

    pub(crate) fn sandbox(&self) -> Option<&Sandbox> {
        self.sandbox.as_ref()
    }

    pub(crate) fn owns(&self, origin: &Origin) -> bool {
        owned(origin, &self.app_schemes)
    }

    pub(crate) fn is_app_owned(&self) -> bool {
        self.owns(&self.origin)
    }

    pub(crate) fn is_from_app(&self) -> bool {
        self.from_app
    }

    pub(crate) fn reach(&self) -> Space {
        if self.is_app_owned() {
            return Space::Local;
        }
        self.origin.tuple().map_or(Space::Public, space_of)
    }

    pub(crate) fn worker(&self) -> Self {
        self.clone()
    }

    pub(crate) fn frame(&self, sandbox: Option<Sandbox>) -> Self {
        Self { origin: Origin::opaque(), app_schemes: self.app_schemes.clone(), sandbox: Sandbox::within(sandbox, self.sandbox.as_ref()), from_app: false }
    }

    pub(crate) fn with_origin(&self, origin: Origin, from_app: bool) -> Self {
        let origin = if allows(self.sandbox.as_ref(), "allow-same-origin") { origin } else { Origin::opaque() };
        Self { origin, from_app, ..self.clone() }
    }

    pub(crate) fn held(self) -> Held {
        Arc::new(Mutex::new(self))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Authority {
    origin: Origin,
    app_schemes: Vec<String>,
    app_owned: bool,
    from_app: bool,
    reach: Space,
}

impl Authority {
    pub(crate) fn of(realm: &Realm) -> Self {
        Self {
            origin: realm.origin.clone(),
            app_schemes: realm.app_schemes.clone(),
            app_owned: realm.is_app_owned(),
            from_app: realm.from_app,
            reach: realm.reach(),
        }
    }

    pub(crate) fn meet(self, other: Option<&Self>) -> Self {
        let Some(other) = other else { return self };
        let origin = if self.origin == other.origin { self.origin } else { Origin::opaque() };
        Self {
            origin,
            app_schemes: self.app_schemes,
            app_owned: self.app_owned && other.app_owned,
            from_app: self.from_app && other.from_app,
            reach: self.reach.min(other.reach),
        }
    }

    pub(crate) fn origin(&self) -> &Origin {
        &self.origin
    }

    pub(crate) fn app_schemes(&self) -> &[String] {
        &self.app_schemes
    }

    pub(crate) fn owns(&self, origin: &Origin) -> bool {
        owned(origin, &self.app_schemes)
    }

    pub(crate) fn is_app_owned(&self) -> bool {
        self.app_owned
    }

    pub(crate) fn is_from_app(&self) -> bool {
        self.from_app
    }

    pub(crate) fn reach(&self) -> Space {
        self.reach
    }

    pub(crate) fn may_go_to(&self, url: &str) -> bool {
        let Ok(url) = url::Url::parse(url) else { return false };
        if self.owns(&Origin::of(&url, &self.app_schemes)) && !self.app_owned && !self.from_app {
            return false;
        }
        host_space(&url) <= self.reach
    }
}

fn owned(origin: &Origin, app_schemes: &[String]) -> bool {
    let Origin::Tuple(origin) = origin else { return false };
    origin == HOME || app_schemes.iter().any(|scheme| origin.strip_prefix(scheme.as_str()).is_some_and(|rest| rest.starts_with("://")))
}

fn space_of(origin: &str) -> Space {
    url::Url::parse(origin).map_or(Space::Public, |url| host_space(&url))
}

fn host_space(url: &url::Url) -> Space {
    match url.host().map(|host| host.to_owned()) {
        Some(url::Host::Domain(name)) if crate::runtime::is_loopback_name(&name) => Space::Local,
        Some(url::Host::Ipv4(address)) => crate::runtime::address_space(address.into()),
        Some(url::Host::Ipv6(address)) => crate::runtime::address_space(address.into()),
        _ => Space::Public,
    }
}

fn app_schemes(init: &serde_json::Value) -> impl Iterator<Item = (String, bool)> + '_ {
    let schemes = init.get("schemes").and_then(serde_json::Value::as_array).map(Vec::as_slice).unwrap_or_default();
    schemes
        .iter()
        .filter_map(|pair| {
            let pair = pair.as_array()?;
            let name = pair.first()?.as_str()?.to_ascii_lowercase();
            Some((name, pair.get(1).and_then(serde_json::Value::as_bool) == Some(true)))
        })
        .filter(|(name, _)| crate::host::schemes::may_be_app_scheme(name))
}

fn standard_schemes(init: &serde_json::Value) -> Vec<String> {
    app_schemes(init).filter_map(|(name, standard)| standard.then_some(name)).collect()
}

fn window_url(init: &serde_json::Value) -> Option<&str> {
    (init.get("kind").and_then(serde_json::Value::as_str) == Some("window")).then(|| init.get("url").and_then(serde_json::Value::as_str)).flatten()
}

pub(crate) fn is_apps_window(init: &serde_json::Value) -> bool {
    let Some(url) = window_url(init) else { return true };
    let Ok(url) = url::Url::parse(url) else { return false };
    match url.scheme() {
        "http" => url.origin().ascii_serialization() == HOME,
        scheme => app_schemes(init).any(|(name, _)| name == scheme),
    }
}

pub(crate) fn read(held: &Held) -> Realm {
    held.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

pub(crate) fn settle(held: &Held, origin: Origin, from_app: bool) -> Realm {
    let mut realm = held.lock().unwrap_or_else(PoisonError::into_inner);
    *realm = realm.with_origin(origin, from_app);
    realm.clone()
}

realm_local! {
    static HELD: RefCell<Option<Held>> = const { RefCell::new(None) };
}

pub(crate) fn adopt(held: Held) {
    HELD.with(|h| *h.borrow_mut() = Some(held));
}

pub(crate) fn clear() {
    HELD.with(|h| h.borrow_mut().take());
}

pub(crate) fn held() -> Option<Held> {
    HELD.with(|h| h.borrow().clone())
}

pub(crate) fn current() -> Realm {
    held().map_or_else(Realm::unset, |held| read(&held))
}

pub(crate) fn is_app_owned() -> bool {
    current().is_app_owned()
}

pub(crate) fn sandbox_allows(token: &str) -> bool {
    allows(current().sandbox(), token)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(init: serde_json::Value) -> Realm {
        Realm::window(&init)
    }

    #[test]
    fn a_window_takes_the_origin_of_the_url_the_launcher_gave_it() {
        let home = window(serde_json::json!({ "kind": "window", "url": "http://acde.local/a/b?c#d" }));
        assert_eq!(home.origin(), &Origin::home());
        assert!(home.is_app_owned());
        let desktop = window(serde_json::json!({ "kind": "desktop", "url": "https://elsewhere.example/" }));
        assert_eq!(desktop.origin(), &Origin::home(), "only a window has a URL of its own");
        let scheme =
            window(serde_json::json!({ "kind": "window", "url": "vscode-file://vscode-app/x.html", "schemes": [["vscode-file", true], ["plain", false]] }));
        assert_eq!(scheme.origin(), &Origin::Tuple("vscode-file://vscode-app".into()));
        assert!(scheme.is_app_owned());
        let plain = window(serde_json::json!({ "kind": "window", "url": "plain://x/y", "schemes": [["plain", false]] }));
        assert!(plain.origin().is_opaque() && !plain.is_app_owned());
        let remote = window(serde_json::json!({ "kind": "window", "url": "https://bank.example/" }));
        assert!(remote.origin().is_opaque(), "a window never takes a web origin the launcher names");
        assert!(!remote.is_app_owned());
        assert_eq!((home.reach(), scheme.reach(), remote.reach(), plain.reach()), (Space::Local, Space::Local, Space::Public, Space::Public));
        for url in ["http://127.0.0.1:5173/", "http://localhost:3000/", "http://192.168.1.2/", "http://acde.local:8080/", "file:///etc/", "data:text/html,x"] {
            let page = window(serde_json::json!({ "kind": "window", "url": url }));
            assert!(page.origin().is_opaque() && !page.is_from_app(), "{url}");
            assert_eq!((page.is_app_owned(), page.reach()), (false, Space::Public), "{url}");
            assert!(!is_apps_window(&serde_json::json!({ "kind": "window", "url": url })), "{url}");
        }
        for scheme in ["https", "http", "file", "blob", "acde"] {
            let init = serde_json::json!({ "kind": "window", "url": format!("{scheme}://bank.example/"), "schemes": [[scheme, true]] });
            let reserved = window(init.clone());
            assert!(reserved.origin().is_opaque() && !reserved.is_app_owned() && !is_apps_window(&init), "{scheme} is never the app's own");
        }
        assert!(is_apps_window(&serde_json::json!({ "kind": "window", "url": "plain://x/y", "schemes": [["plain", false]] })));
        assert!(is_apps_window(&serde_json::json!({ "kind": "desktop", "url": "https://elsewhere.example/" })));
        assert!(is_apps_window(&serde_json::json!({ "kind": "window" })));
        assert_eq!((home.is_from_app(), scheme.is_from_app(), remote.is_from_app(), plain.is_from_app()), (true, true, false, false));
    }

    #[test]
    fn a_document_takes_the_address_space_of_its_origins_host() {
        let top = window(serde_json::json!({ "kind": "window", "url": "http://acde.local/" }));
        for (url, reach) in [
            ("http://127.0.0.1:5173/", Space::Local),
            ("http://localhost:3000/", Space::Local),
            ("http://[::1]/", Space::Local),
            ("http://app.localhost/", Space::Local),
            ("http://192.168.1.2/", Space::Private),
            ("http://[fd00::2]/", Space::Private),
            ("http://router.example/", Space::Public),
        ] {
            let page = top.frame(None).with_origin(Origin::of_url(url, &[]), false);
            assert_eq!((page.is_app_owned(), page.reach()), (false, reach), "{url}");
        }
    }

    #[test]
    fn opaque_origins_are_unequal_and_print_as_null() {
        let (a, b) = (Origin::opaque(), Origin::opaque());
        assert_ne!(a, b);
        assert_eq!((a.serialized(), b.serialized()), ("null".to_owned(), "null".to_owned()));
        assert_eq!(Origin::of_url("data:text/html,x", &[]).serialized(), "null");
        assert_eq!(Origin::of_url("blob:http://acde.local/1234", &[]), Origin::home());
        assert_eq!(Origin::of_url("HTTP://ACDE.local:80/x", &[]), Origin::home());
    }

    #[test]
    fn a_blob_url_takes_its_inner_urls_origin_once_and_a_nested_one_is_opaque() {
        let deep = format!("{}https://a.example/", "blob:".repeat(200_000));
        assert!(Origin::of_url(&deep, &[]).is_opaque());
        let receiver = Origin::Tuple("https://a.example".into());
        assert!(!receiver.matches_target(&deep, &Origin::home()));
        assert_eq!(Origin::of_url("blob:https://a.example/1", &[]), Origin::Tuple("https://a.example".into()));
        assert!(Origin::of_url("blob:blob:https://a.example/1", &[]).is_opaque());
        assert!(!receiver.matches_target("blob:blob:https://a.example/", &Origin::home()));
    }

    #[test]
    fn a_target_origin_matches_only_the_receivers_own() {
        let receiver = Origin::Tuple("https://a.example".into());
        let sender = Origin::home();
        assert!(receiver.matches_target("*", &sender));
        assert!(receiver.matches_target("https://a.example", &sender));
        assert!(receiver.matches_target("https://a.example/path?q", &sender));
        assert!(Origin::Tuple("app://main".into()).matches_target("app://main/index.html", &sender));
        assert!(!Origin::Tuple("app://main".into()).matches_target("app://other", &sender));
        assert!(!receiver.matches_target("https://b.example", &sender));
        assert!(!receiver.matches_target("/", &sender), "'/' is the sender's own origin");
        assert!(Origin::home().matches_target("/", &Origin::home()));
        let opaque = Origin::opaque();
        assert!(!opaque.matches_target("null", &sender));
        assert!(!opaque.matches_target("/", &opaque.clone()), "an opaque origin is never named");
        assert!(opaque.matches_target("*", &sender));
    }

    #[test]
    fn a_frame_is_never_less_sandboxed_than_its_parent() {
        let top = window(serde_json::json!({ "kind": "window", "url": "http://acde.local/" }));
        let unsandboxed = top.frame(None);
        assert_eq!(unsandboxed.sandbox(), None);
        let parent = top.frame(Some(Sandbox::parse(["allow-scripts", "ALLOW-SAME-ORIGIN", "made-up"])));
        assert_eq!(parent.sandbox().map(Sandbox::tokens), Some(&["allow-same-origin", "allow-scripts"][..]));
        let child = parent.frame(Some(Sandbox::parse(["allow-scripts", "allow-popups", "allow-top-navigation"])));
        assert_eq!(child.sandbox().map(Sandbox::tokens), Some(&["allow-scripts"][..]));
        let inherited = parent.frame(None);
        assert_eq!(inherited.sandbox(), parent.sandbox());
        let settled = child.with_origin(Origin::home(), true);
        assert!(settled.origin().is_opaque(), "no allow-same-origin: opaque whatever the document");
        assert!(settled.is_from_app() && !settled.is_app_owned(), "an opaque document the app supplied");
        assert_eq!(top.frame(None).with_origin(Origin::home(), true).origin(), &Origin::home());
        assert!(!top.frame(None).is_from_app(), "a frame has no document of the app's until one lands");
    }
}
