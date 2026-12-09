pub(super) mod caches;
pub(super) mod idb;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::storage::{Lease, LocalArea, Place, Subscription, Text};

use crate::host::binding::{Args, Callback, Error, ErrorKind, Later, Value};

struct State {
    lease: Lease,
    subscription: Subscription,
    on_change: Arc<Mutex<Option<Callback>>>,
}

crate::host::realm::realm_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static UNSTORED_COOKIES: RefCell<Option<Arc<crate::storage::CookieJar>>> = const { RefCell::new(None) };
}

pub fn place(wanted: &serde_json::Value) -> Option<Place> {
    place_of(wanted.get("storage")?)
}

fn place_of(storage: &serde_json::Value) -> Option<Place> {
    let key = storage.get("key")?.as_str()?.to_owned();
    let path = |name: &str| storage.get(name).and_then(serde_json::Value::as_str).map(PathBuf::from).filter(|p| p.is_absolute());
    Some(Place { key, dir: path("dir"), legacy: path("legacy") })
}

pub(crate) fn adopt(place: Place) -> Option<Lease> {
    if !crate::host::origin::is_app_owned() {
        let origin = crate::host::origin::current().origin().serialized();
        log::warn!("{}: a document of {origin} gets none of the app's storage", crate::host::rt::web_name());
        return None;
    }
    let lease = Lease::open(place);
    let on_change: Arc<Mutex<Option<Callback>>> = Arc::default();
    let listener = on_change.clone();
    let subscription = lease.local().subscribe(move |change| {
        let callback = listener.lock().ok().and_then(|c| c.clone());
        if let Some(callback) = callback {
            callback.call(vec![text(change.key.as_deref()), text(change.old.as_deref()), text(change.new.as_deref()), change.url.clone().into()]);
        }
    });
    STATE.with(|s| *s.borrow_mut() = Some(State { lease: lease.clone(), subscription, on_change }));
    Some(lease)
}

pub fn clear() {
    let state = STATE.with(|s| s.borrow_mut().take());
    drop(state);
}

fn released() -> Error {
    Error::new(ErrorKind::Error, "storage: released")
}

fn with_local<R>(f: impl FnOnce(&Arc<LocalArea>, u64) -> R) -> Result<R, Error> {
    let found = STATE.with(|s| s.borrow().as_ref().map(|s| (s.lease.local().clone(), s.subscription.id())));
    let (area, source) = found.ok_or_else(released)?;
    Ok(f(&area, source))
}

fn text(text: Option<&[u16]>) -> Value {
    text.map_or(Value::Null, |units| Value::Utf16(units.to_vec()))
}

fn utf16(args: &mut dyn Args, i: usize) -> Text {
    args.utf16(i).into()
}

fn with_jar<R>(f: impl FnOnce(&crate::storage::CookieJar) -> R) -> R {
    f(&jar())
}

pub(crate) fn jar() -> Arc<crate::storage::CookieJar> {
    if let Some(stored) = STATE.with(|s| s.borrow().as_ref().map(|s| s.lease.cookies().clone())) {
        return stored;
    }
    UNSTORED_COOKIES.with(|jar| jar.borrow_mut().get_or_insert_with(|| crate::storage::CookieJar::open(None, crate::storage::now_ms())).clone())
}

fn lease() -> Result<Lease, Error> {
    STATE.with(|s| s.borrow().as_ref().map(|s| s.lease.clone())).ok_or_else(released)
}

crate::host::binding::natives! { pub(crate) LOCAL:
    "length" => fn length(args) { with_local(|area, _| area.len().into()) }
    "key" => fn key(args) {
        let index = args.f64(0);
        if !(0.0..usize::MAX as f64).contains(&index) {
            return Ok(Value::Null);
        }
        with_local(|area, _| text(area.key(index as usize).as_deref()))
    }
    "get" => fn get(args) {
        let key = utf16(args, 0);
        with_local(|area, _| text(area.get(&key).as_deref()))
    }
    "set" => fn set(args) {
        let key = utf16(args, 0);
        let value = utf16(args, 1);
        let url = args.string(2);
        with_local(|area, source| area.set(key, value, source, &url).is_ok().into())
    }
    "remove" => fn remove(args) {
        let key = utf16(args, 0);
        let url = args.string(1);
        with_local(|area, source| area.remove(&key, source, &url)).map(|_| Value::Undefined)
    }
    "clear" => fn clear_area(args) {
        let url = args.string(0);
        with_local(|area, source| area.clear(source, &url)).map(|_| Value::Undefined)
    }
    "keys" => fn keys(args) { with_local(|area, _| Value::Array(area.keys().iter().map(|k| text(Some(k))).collect())) }
}

thread_local! {
    static HELD: RefCell<HashMap<u32, Lease>> = RefCell::new(HashMap::new());
    static NEXT_HELD: Cell<u32> = const { Cell::new(1) };
}

crate::host::binding::natives! { pub(crate) HOLD:
    "holdStorage" => fn hold_storage(args) {
        let Some(place) = args.given_json(0).as_ref().and_then(place_of) else {
            return Err(Error::new(ErrorKind::Type, "holdStorage({key, dir, legacy})"));
        };
        let id = NEXT_HELD.with(|next| {
            let id = next.get();
            next.set(id.checked_add(1).unwrap_or(1));
            id
        });
        let lease = Lease::open(place);
        HELD.with(|held| held.borrow_mut().insert(id, lease));
        Ok(id.into())
    }
    "releaseStorage" => fn release_storage(args) {
        let id = args.u32(0);
        let lease = HELD.with(|held| held.borrow_mut().remove(&id));
        let released = lease.is_some();
        drop(lease);
        Ok(released.into())
    }
}

crate::host::binding::natives! { pub(crate) COOKIES:
    "set" => fn set_cookie(args) {
        let line = args.string(0);
        let target = args.string(1);
        with_jar(|jar| jar.store(&line, &target, crate::storage::Access::Script, crate::storage::now_ms()));
        Ok(Value::Undefined)
    }
    "get" => fn cookie_header(args) {
        let target = args.string(0);
        Ok(with_jar(|jar| jar.header(&target, crate::storage::Access::Script, crate::storage::now_ms())).into())
    }
}

crate::host::binding::natives! { pub(crate) STORAGE:
    "onChange" => fn on_change(args) {
        let callback = args.callback(0);
        STATE.with(|s| {
            if let Some(state) = s.borrow().as_ref()
                && let Ok(mut slot) = state.on_change.lock()
            {
                *slot = callback;
            }
        });
        Ok(Value::Undefined)
    }
    "estimate" => fn estimate(args) {
        let lease = lease()?;
        Ok(Value::Later(Later::new("acde-storage-estimate", move || {
            let (usage, quota) = lease.estimate();
            Ok(Value::Object(vec![("usage", (usage as f64).into()), ("quota", (quota as f64).into())]))
        })))
    }
    "privateDirectory" => fn private_directory(args) {
        let lease = lease()?;
        let dir = lease.files_dir().join("opfs");
        let made = {
            let mut builder = std::fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            builder.create(&dir)
        };
        if let Err(e) = made {
            log::warn!("storage: the private folder {} cannot be made: {e}", dir.display());
            return Err(Error::new(ErrorKind::Error, "UnknownError: the private folder cannot be made"));
        }
        match crate::host::picker::adopt(&dir.to_string_lossy()) {
            Ok(path) => Ok(path.into()),
            Err(e) => {
                log::warn!("storage: the private folder {} cannot be opened: {e}", dir.display());
                Err(Error::new(ErrorKind::Error, "UnknownError: the private folder cannot be opened"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored_in(init: serde_json::Value) -> bool {
        crate::host::origin::adopt(crate::host::origin::Realm::window(&init).held());
        let lease = adopt(Place { key: "app".into(), dir: None, legacy: None });
        let stored = lease.is_some();
        jar().store("sid=1", "/", crate::storage::Access::Script, crate::storage::now_ms());
        let seen = jar().header("/", crate::storage::Access::Script, crate::storage::now_ms());
        clear();
        UNSTORED_COOKIES.with(|jar| jar.borrow_mut().take());
        crate::host::origin::clear();
        assert_eq!(seen, "sid=1");
        stored
    }

    #[test]
    fn only_a_document_of_the_apps_own_origins_gets_its_storage() {
        assert!(stored_in(serde_json::json!({ "kind": "window", "url": "http://acde.local/index.html" })));
        assert!(stored_in(serde_json::json!({ "kind": "window", "url": "app://main/", "schemes": [["app", true]] })));
        assert!(!stored_in(serde_json::json!({ "kind": "window", "url": "https://bank.example/" })), "a remote document");
        assert!(!stored_in(serde_json::json!({ "kind": "window", "url": "app://main/", "schemes": [["app", false]] })), "an opaque origin");
        crate::host::origin::clear();
        assert!(adopt(Place { key: "app".into(), dir: None, legacy: None }).is_none(), "a realm with no origin");
    }
}
