use std::cell::RefCell;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::host::binding::Error;
use crate::model::Event;

const TRANSIENT: Duration = Duration::from_secs(5);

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

#[derive(Default)]
struct State {
    last: Option<Instant>,
    pressed: bool,
    focused: Option<bool>,
    locked: bool,
    relock: bool,
}

impl State {
    fn transient(&self, now: Instant) -> bool {
        self.last.is_some_and(|last| now.saturating_duration_since(last) < TRANSIENT)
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

    fn note(&self, event: &Event, now: Instant) {
        let mut state = self.state();
        match &*event.kind {
            "pointerdown" => state.pressed = true,
            "pointerup" | "pointercancel" => state.pressed = false,
            "activate" => state.focused = Some(true),
            "deactivate" => {
                state.focused = Some(false);
                state.pressed = false;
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
        if self.realm != Realm::Frame && activates(event) {
            state.last = Some(now);
        }
    }
}

fn activates(event: &Event) -> bool {
    match &*event.kind {
        "keydown" => event.key.as_deref() != Some("Escape"),
        "pointerdown" | "pointerup" | "framebutton" => true,
        _ => false,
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

pub(crate) fn require_focused(what: &str) -> Result<(), Error> {
    decide(what, |state, now| match (state.focused, state.transient(now)) {
        (Some(false), _) => Err("the window is not focused"),
        (_, true) => Ok(()),
        (_, false) => Err(NO_GESTURE),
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
    fn input_into_a_frame_never_activates_it() {
        page(Realm::Frame, |user| {
            note(&[event("keydown", Some("v")), event("pointerdown", None)]);
            user.grant();
            assert!(!transient());
            assert!(require("readClipboard").is_err());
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
            assert!(require_focused("readClipboard").is_ok());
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

    #[test]
    fn an_unfocused_window_does_not_read_the_clipboard() {
        page(Realm::Window, |user| {
            note(&[event("keydown", Some("v")), event("deactivate", None)]);
            assert!(require("setClipboard").is_ok());
            assert!(require_focused("readClipboard").is_err());
            note(&[event("activate", None)]);
            assert!(require_focused("readClipboard").is_ok());
            note(&[event("deactivate", None)]);
            user.grant();
            assert!(require_focused("readClipboard").is_ok(), "Edit > Paste from the desktop's menu bar, which took the focus");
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
