use std::cell::RefCell;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::host::binding::Error;
use crate::model::Event;

const TRANSIENT: Duration = Duration::from_secs(5);
const DROPPED_URIS_MOST: usize = 256 * 1024;
const URI_LIST: &str = "text/uri-list";

const KEY_V: u32 = 47;
const KEY_INSERT: u32 = 110;
const CTRL: u8 = 1;
const SHIFT: u8 = 2;
const ALT: u8 = 4;
const META: u8 = 8;
const MODIFIERS: [(u32, u8); 8] = [(29, CTRL), (97, CTRL), (42, SHIFT), (54, SHIFT), (56, ALT), (100, ALT), (125, META), (126, META)];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Realm {
    Desktop,
    Window,
    #[default]
    Frame,
}

impl Realm {
    pub(crate) fn of(init: &serde_json::Value) -> Self {
        match init.get("kind").and_then(serde_json::Value::as_str) {
            Some("desktop") => Realm::Desktop,
            Some("window") => Realm::Window,
            _ => Realm::Frame,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flavour<'a> {
    Types,
    Mime(&'a str),
    Files,
}

struct Paste {
    at: Instant,
    types: bool,
    files: bool,
    read: Vec<String>,
}

impl Paste {
    fn new(at: Instant) -> Self {
        Self { at, types: false, files: false, read: Vec::new() }
    }

    fn take(&mut self, flavour: Flavour<'_>) -> bool {
        let taken = match flavour {
            Flavour::Types => &mut self.types,
            Flavour::Files => &mut self.files,
            Flavour::Mime(mime) => {
                let mime = mime.trim().to_ascii_lowercase();
                if self.read.contains(&mime) {
                    return false;
                }
                self.read.push(mime);
                return true;
            }
        };
        !std::mem::replace(taken, true)
    }
}

#[derive(Default)]
struct State {
    last: Option<Instant>,
    pressed: bool,
    focused: Option<bool>,
    locked: bool,
    relock: bool,
    held: Vec<u32>,
    paste: Option<Paste>,
    dropped: Option<(String, Instant)>,
}

impl State {
    fn transient(&self, now: Instant) -> bool {
        self.last.is_some_and(|last| now.saturating_duration_since(last) < TRANSIENT)
    }

    fn holds(&self, modifier: u8) -> bool {
        self.held.iter().any(|code| MODIFIERS.iter().any(|&(held, bit)| held == *code && bit == modifier))
    }

    fn track(&mut self, event: &Event) {
        let Some(code) = event.code.filter(|code| MODIFIERS.iter().any(|(held, _)| held == code)) else { return };
        match &*event.kind {
            "keydown" if !self.held.contains(&code) => self.held.push(code),
            "keyup" => self.held.retain(|held| *held != code),
            _ => {}
        }
    }

    fn pastes(&self, event: &Event) -> bool {
        if event.kind != "keydown" {
            return false;
        }
        let (ctrl, shift, alt, meta) = (self.holds(CTRL), self.holds(SHIFT), self.holds(ALT), self.holds(META));
        if cfg!(target_os = "macos") {
            return meta && !ctrl && is_v(event);
        }
        (ctrl && !meta && is_v(event)) || (shift && !ctrl && !alt && !meta && event.code == Some(KEY_INSERT))
    }

    fn open_paste(&mut self, now: Instant) {
        self.paste = Some(Paste::new(now));
    }

    fn pasting(&mut self, now: Instant) -> Option<&mut Paste> {
        self.paste.as_mut().filter(|paste| now.saturating_duration_since(paste.at) < TRANSIENT)
    }
}

fn is_v(event: &Event) -> bool {
    let typed = event.key.as_deref().filter(|key| key.chars().next().is_some_and(|c| c >= ' ' && c != '\x7f'));
    match typed {
        Some(key) => key.eq_ignore_ascii_case("v"),
        None => event.code == Some(KEY_V),
    }
}

#[derive(Default)]
pub(crate) struct User {
    realm: Realm,
    state: Mutex<State>,
}

impl User {
    pub(crate) fn new(realm: Realm) -> Self {
        Self { realm, state: Mutex::default() }
    }

    pub(crate) fn realm(&self) -> Realm {
        self.realm
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn grant(&self) {
        if self.realm != Realm::Frame {
            let mut state = self.state();
            state.last = Some(Instant::now());
            state.focused = None;
        }
    }

    pub(crate) fn paste(&self) {
        if self.realm != Realm::Frame {
            let now = Instant::now();
            let mut state = self.state();
            state.last = Some(now);
            state.focused = None;
            state.open_paste(now);
        }
    }

    pub(crate) fn take_drop(&self) -> Option<String> {
        self.take_drop_at(Instant::now())
    }

    fn take_drop_at(&self, now: Instant) -> Option<String> {
        let (uris, at) = self.state().dropped.take()?;
        (now.saturating_duration_since(at) < TRANSIENT).then_some(uris)
    }

    fn activates(&self, event: &Event) -> bool {
        match &*event.kind {
            "keydown" => event.key.as_deref() != Some("Escape"),
            "pointerdown" => true,
            "pointerup" | "framebutton" => self.realm != Realm::Frame,
            _ => false,
        }
    }

    fn note(&self, event: &Event, now: Instant) {
        let mut state = self.state();
        state.track(event);
        if state.pastes(event) {
            state.open_paste(now);
        }
        match &*event.kind {
            "pointerdown" => state.pressed = true,
            "pointerup" | "pointercancel" => state.pressed = false,
            "activate" => state.focused = Some(true),
            "deactivate" => {
                state.focused = Some(false);
                state.pressed = false;
                state.held.clear();
                state.paste = None;
            }
            "dnddrop" => {
                let uris = event.data.as_ref().and_then(|data| data.get(URI_LIST)).filter(|uris| !uris.is_empty() && uris.len() <= DROPPED_URIS_MOST);
                state.dropped = uris.map(|uris| (uris.clone(), now));
            }
            "pointerlock" => {
                let lost = event.title.as_deref() == Some("lost");
                state.locked = !lost && event.code == Some(1);
                if lost {
                    state.relock = false;
                }
            }
            _ => {}
        }
        if self.activates(event) {
            state.last = Some(now);
        }
    }
}

crate::host::realm::realm_local! {
    static USER: RefCell<Option<Arc<User>>> = RefCell::new(None);
}

pub(crate) fn adopt(user: Arc<User>) {
    USER.with(|u| *u.borrow_mut() = Some(user));
}

pub(crate) fn clear() {
    let user = USER.with(|u| u.borrow_mut().take());
    drop(user);
}

fn with_user<R>(f: impl FnOnce(&User) -> R) -> R {
    match USER.with(|u| u.borrow().clone()) {
        Some(user) => f(&user),
        None => f(&User::default()),
    }
}

pub(crate) fn realm() -> Realm {
    with_user(User::realm)
}

pub(crate) fn note(events: &[Event]) {
    let now = Instant::now();
    with_user(|user| events.iter().for_each(|event| user.note(event, now)));
}

pub(crate) fn relayed(events: &[Event]) {
    let now = Instant::now();
    with_user(|user| {
        if events.iter().any(|event| user.activates(event)) {
            user.state().last = Some(now);
        }
    });
}

pub(crate) fn let_go() {
    with_user(|user| user.state().held.clear());
}

pub(crate) fn transient() -> bool {
    with_user(|user| user.state().transient(Instant::now()))
}

fn refused(what: &str, why: &str) -> Error {
    Error::failure(format!("{what}: {why}"), None, "NotAllowedError")
}

fn decide(what: &str, decide: impl FnOnce(&mut State, Instant) -> Result<(), &'static str>) -> Result<(), Error> {
    with_user(|user| match user.realm {
        Realm::Desktop => Ok(()),
        Realm::Window | Realm::Frame => decide(&mut user.state(), Instant::now()).map_err(|why| refused(what, why)),
    })
}

const NO_GESTURE: &str = "the page has no user activation (a key press or click in the last 5 s)";

pub(crate) fn require(what: &str) -> Result<(), Error> {
    decide(what, |state, now| if state.transient(now) { Ok(()) } else { Err(NO_GESTURE) })
}

pub(crate) fn paste(what: &str, flavour: Flavour<'_>) -> Result<(), Error> {
    decide(what, |state, now| {
        if state.focused == Some(false) {
            return Err("the window is not focused");
        }
        let Some(paste) = state.pasting(now) else {
            return Err("the user did not paste (the platform's paste keys or a Paste menu item in the last 5 s)");
        };
        if paste.take(flavour) { Ok(()) } else { Err("this paste already read that from the clipboard") }
    })
}

pub(crate) fn consume(what: &str) -> Result<(), Error> {
    decide(what, |state, now| {
        if !state.transient(now) {
            return Err(NO_GESTURE);
        }
        state.last = None;
        Ok(())
    })
}

pub(crate) fn drag(what: &str) -> Result<(), Error> {
    decide(what, |state, _| {
        if !state.pressed {
            return Err("a drag starts only while a pointer button is held");
        }
        state.pressed = false;
        Ok(())
    })
}

pub(crate) fn lock_pointer(what: &str) -> Result<(), Error> {
    decide(what, |state, now| {
        if !state.transient(now) && !state.relock {
            return Err(NO_GESTURE);
        }
        state.relock = false;
        Ok(())
    })
}

pub(crate) fn unlock_pointer() {
    with_user(|user| {
        let mut state = user.state();
        if state.locked {
            state.locked = false;
            state.relock = true;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str, key: Option<&str>) -> Event {
        Event { kind: kind.to_owned().into(), key: key.map(str::to_owned), ..Default::default() }
    }

    fn page(realm: Realm, run: impl FnOnce(&Arc<User>)) {
        let user = Arc::new(User::new(realm));
        adopt(user.clone());
        run(&user);
        clear();
    }

    #[test]
    fn real_input_gives_transient_activation_that_expires() {
        page(Realm::Window, |user| {
            assert!(!transient());
            note(&[event("keydown", Some("Escape")), event("pointermove", None), event("keyup", Some("a"))]);
            assert!(!transient(), "Escape, moves and key releases do not activate");
            note(&[event("keydown", Some("a"))]);
            assert!(transient());
            user.state().last = Some(Instant::now() - TRANSIENT);
            assert!(!transient(), "activation lasts {TRANSIENT:?}");
        });
    }

    #[test]
    fn a_frame_is_activated_by_the_presses_and_keys_delivered_to_it() {
        page(Realm::Frame, |user| {
            note(&[event("pointerup", None), event("framebutton", None), event("activate", None)]);
            user.grant();
            assert!(!transient(), "releases, relayed focus and the launcher's grant do not activate a frame");
            assert!(require("setClipboard").is_err());
            note(&[event("keydown", Some("a"))]);
            assert!(transient(), "a key routed to the frame activates it");
            user.state().last = None;
            note(&[event("pointerdown", None)]);
            assert!(transient(), "a press that landed in the frame activates it");
            note(&paste_keys());
            assert!(paste("readClipboard", Flavour::Types).is_ok(), "the paste keys routed to a focused frame paste in it");
        });
    }

    #[test]
    fn the_launcher_activates_the_page_it_hands_a_menu_click_to() {
        page(Realm::Window, |user| {
            assert!(require("setClipboard").is_err());
            user.grant();
            assert!(require("setClipboard").is_ok());
        });
    }

    #[test]
    fn consuming_ends_the_activation_and_the_desktop_needs_none() {
        page(Realm::Window, |_| {
            note(&[event("pointerdown", None)]);
            assert!(consume("requestState(fullscreen)").is_ok());
            assert!(consume("requestState(fullscreen)").is_err(), "one gesture, one full screen");
            assert!(require("requestGrab").is_err());
        });
        page(Realm::Desktop, |_| {
            assert!(!transient(), "the desktop's paste window still follows its real input");
            assert!(consume("requestState(fullscreen)").is_ok());
            assert!(drag("startDrag").is_ok());
            assert!(paste("readClipboard", Flavour::Types).is_ok());
            assert!(paste("readClipboard", Flavour::Types).is_ok(), "the desktop reads as it needs");
        });
    }

    #[test]
    fn a_drag_starts_once_per_held_pointer() {
        page(Realm::Window, |_| {
            assert!(drag("startDrag").is_err());
            note(&[event("pointerdown", None)]);
            assert!(drag("startDrag").is_ok());
            assert!(drag("startDrag").is_err(), "the embedder owns the pointer once the drag started");
            note(&[event("pointerup", None), event("keydown", Some("a"))]);
            assert!(drag("startDrag").is_err(), "a key press is no drag");
        });
    }

    fn key(kind: &str, code: u32, key: &str) -> Event {
        Event { kind: kind.to_owned().into(), code: Some(code), key: Some(key.to_owned()), ..Default::default() }
    }

    fn paste_keys() -> [Event; 2] {
        if cfg!(target_os = "macos") {
            [key("keydown", 125, "Meta"), key("keydown", KEY_V, "v")]
        } else {
            [key("keydown", 29, "Control"), key("keydown", KEY_V, "v")]
        }
    }

    #[test]
    fn only_the_platforms_paste_keys_open_a_paste() {
        page(Realm::Window, |_| {
            let wrong = if cfg!(target_os = "macos") { 29 } else { 125 };
            for keys in [
                vec![key("keydown", KEY_V, "v")],
                vec![key("keydown", 42, "Shift"), key("keydown", KEY_V, "V")],
                vec![key("keydown", wrong, "x"), key("keydown", KEY_V, "v")],
                vec![key("keydown", 46, "c")],
            ] {
                note(&keys);
                assert!(paste("readClipboard", Flavour::Types).is_err(), "{keys:?}");
                note(&[event("deactivate", None), event("activate", None)]);
            }
            note(&paste_keys());
            assert!(paste("readClipboard", Flavour::Types).is_ok());
            let [modifier, _] = paste_keys();
            let away = [event("deactivate", None), event("activate", None)];
            note(&away);
            note(&[modifier.clone(), key("keyup", KEY_V, "v"), key("keyup", modifier.code.unwrap(), "x"), key("keydown", KEY_V, "v")]);
            assert!(paste("readClipboard", Flavour::Mime("text/plain")).is_err(), "the modifier was let go");
            note(&[modifier.clone(), key("keydown", 47, "\u{16}")]);
            assert!(paste("readClipboard", Flavour::Mime("text/plain")).is_ok(), "a control character falls back to the key's position");
            note(&away);
            note(&[modifier, key("keydown", 47, "k")]);
            assert!(paste("readClipboard", Flavour::Mime("text/plain")).is_err(), "a layout that types k there does not paste");
        });
        if !cfg!(target_os = "macos") {
            page(Realm::Window, |_| {
                note(&[key("keydown", 42, "Shift"), key("keydown", KEY_INSERT, "Insert")]);
                assert!(paste("readClipboard", Flavour::Types).is_ok(), "Shift+Insert pastes");
            });
        }
    }

    #[test]
    fn keys_routed_to_a_frame_activate_the_parent_but_never_paste_in_it() {
        page(Realm::Window, |_| {
            relayed(&paste_keys());
            assert!(transient(), "an ancestor of the frame the user typed into is activated");
            assert!(paste("readClipboard", Flavour::Types).is_err(), "but the paste was the frame's");
            let [modifier, v] = paste_keys();
            note(&[modifier]);
            let_go();
            note(&[v]);
            assert!(paste("readClipboard", Flavour::Types).is_err(), "a modifier held when the focus moved is let go");
        });
    }

    #[test]
    fn a_paste_reads_each_flavour_once_while_it_lasts() {
        page(Realm::Window, |user| {
            note(&paste_keys());
            assert!(paste("clipboardTypes", Flavour::Types).is_ok());
            assert!(paste("clipboardTypes", Flavour::Types).is_err());
            assert!(paste("readClipboard", Flavour::Mime("text/plain")).is_ok());
            assert!(paste("readClipboard", Flavour::Mime("Text/Plain ")).is_err(), "the same flavour however it is spelt");
            assert!(paste("readClipboard", Flavour::Mime("image/png")).is_ok());
            assert!(paste("pasted", Flavour::Files).is_ok());
            assert!(paste("pasted", Flavour::Files).is_err());
            note(&[key("keydown", KEY_V, "v")]);
            assert!(paste("readClipboard", Flavour::Mime("text/plain")).is_ok(), "a new paste, a new read");
            user.state().paste.as_mut().unwrap().at = Instant::now() - TRANSIENT;
            assert!(paste("readClipboard", Flavour::Mime("text/html")).is_err(), "a paste lasts {TRANSIENT:?}");
            note(&paste_keys());
            note(&[event("deactivate", None)]);
            assert!(paste("readClipboard", Flavour::Mime("text/html")).is_err(), "leaving the window ends the paste");
            user.grant();
            assert!(paste("readClipboard", Flavour::Mime("text/html")).is_err(), "a menu click is no paste");
            user.paste();
            assert!(paste("readClipboard", Flavour::Mime("text/html")).is_ok(), "Edit > Paste from a menu the desktop drew, which took the focus");
            assert!(transient(), "and activates the page");
        });
        page(Realm::Frame, |user| {
            user.paste();
            assert!(paste("readClipboard", Flavour::Types).is_err(), "the launcher pastes into windows, not frames");
        });
    }

    #[test]
    fn a_page_relocks_the_pointer_it_released_itself_but_not_one_the_user_took_back() {
        page(Realm::Window, |user| {
            assert!(lock_pointer("lockPointer").is_err());
            note(&[event("pointerdown", None)]);
            assert!(lock_pointer("lockPointer").is_ok());
            note(&[Event { kind: "pointerlock".to_owned().into(), code: Some(1), ..Default::default() }]);
            user.state().last = None;
            unlock_pointer();
            assert!(lock_pointer("lockPointer").is_ok(), "the page released it, so it may take it again");
            note(&[Event { kind: "pointerlock".to_owned().into(), code: Some(1), ..Default::default() }]);
            note(&[Event { kind: "pointerlock".to_owned().into(), title: Some("lost".into()), ..Default::default() }]);
            unlock_pointer();
            assert!(lock_pointer("lockPointer").is_err(), "the user pressed Escape: a new gesture is needed");
        });
    }
}

#[cfg(test)]
mod drop_tests {
    use super::*;

    fn drop_of(uris: Option<&str>) -> Event {
        let data = uris.map(|uris| [(URI_LIST.to_owned(), uris.to_owned()), ("text/plain".to_owned(), "x".to_owned())].into_iter().collect());
        Event { kind: "dnddrop".into(), data, ..Default::default() }
    }

    #[test]
    fn the_launcher_takes_a_delivered_drop_once_while_it_is_fresh() {
        let user = User::new(Realm::Window);
        assert_eq!(user.take_drop(), None, "nothing was dropped");
        let now = Instant::now();
        user.note(&drop_of(Some("file:///tmp/j8probe/a.txt")), now);
        assert_eq!(user.take_drop_at(now), Some("file:///tmp/j8probe/a.txt".to_owned()));
        assert_eq!(user.take_drop_at(now), None, "a drop is taken once");
        user.note(&drop_of(Some("file:///tmp/j8probe/b.txt")), now);
        assert_eq!(user.take_drop_at(now + TRANSIENT), None, "a stale drop is not handed out");
        assert_eq!(user.take_drop_at(now), None, "and it is gone");
    }

    #[test]
    fn only_the_latest_drop_with_a_uri_list_of_bounded_size_is_held() {
        let user = User::new(Realm::Window);
        let now = Instant::now();
        user.note(&drop_of(Some("file:///tmp/j8probe/a.txt")), now);
        user.note(&drop_of(None), now);
        assert_eq!(user.take_drop_at(now), None, "a drop without files replaces the last one");
        user.note(&drop_of(Some(&"x".repeat(DROPPED_URIS_MOST + 1))), now);
        assert_eq!(user.take_drop_at(now), None, "an oversized list is not cut, it is refused");
        user.note(&drop_of(Some("file:///tmp/j8probe/c.txt")), now);
        user.note(&Event { kind: "keydown".into(), key: Some("a".into()), ..Default::default() }, now);
        assert_eq!(user.take_drop_at(now), Some("file:///tmp/j8probe/c.txt".to_owned()), "other input keeps the drop");
    }
}
