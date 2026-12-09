use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use super::surface::lock;
use crate::host::binding::{Error, ErrorKind};

const LOOK_AGAIN: Duration = Duration::from_millis(100);

#[derive(Default)]
pub(crate) struct Dialogs {
    given: Mutex<Given>,
    arrived: Condvar,
}

#[derive(Default)]
struct Given {
    issued: u32,
    open: HashSet<u32>,
    answers: HashMap<u32, String>,
}

impl Dialogs {
    fn issue(&self) -> u32 {
        let mut given = lock(&self.given);
        given.issued = given.issued.wrapping_add(1).max(1);
        let token = given.issued;
        given.open.insert(token);
        token
    }

    fn wait(&self, token: u32, stopping: &AtomicBool) -> Result<Option<String>, Error> {
        let mut given = lock(&self.given);
        if !given.open.contains(&token) {
            return Err(Error::new(ErrorKind::Error, format!("dialog.wait: {token} is not a dialog this page opened")));
        }
        loop {
            if let Some(answer) = given.answers.remove(&token) {
                given.open.remove(&token);
                return Ok(Some(answer));
            }
            if stopping.load(Ordering::SeqCst) {
                given.open.remove(&token);
                return Ok(None);
            }
            given = match self.arrived.wait_timeout(given, LOOK_AGAIN) {
                Ok((given, _)) => given,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
    }

    pub(crate) fn answer(&self, token: u32, answer: String) {
        let mut given = lock(&self.given);
        if given.open.contains(&token) {
            given.answers.insert(token, answer);
        }
        drop(given);
        self.arrived.notify_all();
    }
}

crate::host::realm::realm_local! {
    static DIALOGS: RefCell<Option<Arc<Dialogs>>> = RefCell::new(None);
}

thread_local! {
    static STOPPING: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

pub(crate) fn adopt(dialogs: Arc<Dialogs>) {
    DIALOGS.with(|d| *d.borrow_mut() = Some(dialogs));
}

pub(crate) fn clear() {
    let dialogs = DIALOGS.with(|d| d.borrow_mut().take());
    drop(dialogs);
}

fn dialogs() -> Result<Arc<Dialogs>, Error> {
    DIALOGS.with(|d| d.borrow().clone()).ok_or_else(|| Error::new(ErrorKind::Error, "dialog: this web shows no dialogs"))
}

pub(crate) fn watch_stopping(stopping: Arc<AtomicBool>) {
    STOPPING.with(|s| *s.borrow_mut() = Some(stopping));
}

/// the stopping flag of the page running on this thread; `None` off a page's thread
pub(crate) fn page_stopping() -> Option<Arc<AtomicBool>> {
    STOPPING.with(|s| s.borrow().clone())
}

fn wait_idle(token: u32) -> Result<Option<String>, Error> {
    let dialogs = dialogs()?;
    let stopping = STOPPING.with(|s| s.borrow().clone()).unwrap_or_default();
    idle(|| dialogs.wait(token, &stopping))
}


fn idle<T>(wait: impl FnOnce() -> T) -> T {
    wait()
}

crate::host::binding::natives! { pub(crate) DIALOG:
    "token" => fn dialog_token(args) {
        if !crate::host::origin::sandbox_allows("allow-modals") {
            return Err(Error::failure("dialog: this frame's sandbox has no 'allow-modals'", None, "NotAllowedError"));
        }
        Ok(dialogs()?.issue().into())
    }
    "wait" => fn dialog_wait(args) {
        let token = args.u32(0);
        Ok(wait_idle(token)?.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_wait_ends_with_the_answer_given_before_or_after_it() {
        let dialogs = Arc::new(Dialogs::default());
        let stopping = AtomicBool::new(false);
        let early = dialogs.issue();
        dialogs.answer(early, "early".into());
        assert_eq!(dialogs.wait(early, &stopping).unwrap().as_deref(), Some("early"));
        let token = dialogs.issue();
        let late = dialogs.clone();
        let giver = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            late.answer(token, r#"{"accept":true}"#.into());
        });
        assert_eq!(dialogs.wait(token, &stopping).unwrap().as_deref(), Some(r#"{"accept":true}"#));
        giver.join().unwrap();
    }

    #[test]
    fn a_stopping_web_stops_waiting_without_an_answer() {
        let dialogs = Arc::new(Dialogs::default());
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            stop.store(true, Ordering::SeqCst);
        });
        let token = dialogs.issue();
        let started = Instant::now();
        assert_eq!(dialogs.wait(token, &stopping).unwrap(), None);
        assert!(started.elapsed() < Duration::from_secs(1), "it looks again at least every 100 ms");
        stopper.join().unwrap();
        dialogs.answer(token, "{}".into());
        let given = lock(&dialogs.given);
        assert!(given.answers.is_empty() && given.open.is_empty(), "a late answer to a stopped page is dropped, not kept");
    }

    #[test]
    fn a_j8_dialog_wait_returns_the_host_answer() {
        use j8::frame::{CodeKind, ScriptKind, Source};

        let dialogs = Arc::new(Dialogs::default());
        let platform = j8::platform::DefaultPlatform::default();
        j8::EventLoopSet::scope(&platform, std::num::NonZeroUsize::MIN, |set| {
            let js = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            let adopted = dialogs.clone();
            js.enter(|a| {
                adopt(adopted);
                let dialog = a.object();
                crate::host::j8web::dom::install(a, dialog, DIALOG).unwrap();
                let global = a.eval_code("globalThis", CodeKind::Eval).unwrap();
                a.set_named(global, "dialog", dialog.into()).unwrap();
            });
            let token = js.eval(&Source { text: "var token = dialog.token(); token", file: "dialog.js" }, ScriptKind::Classic).unwrap();
            let token = js.enter(|a| a.local(&token).as_number()).unwrap() as u32;
            let waiting = js.submit(&Source { text: "JSON.parse(dialog.wait(token)).text", file: "dialog.js" }, ScriptKind::Classic);
            dialogs.answer(token, r#"{"accept":true,"text":"answer"}"#.into());
            let value = js.wait(waiting).unwrap();
            assert_eq!(js.enter(|a| a.local(&value).as_string().map(|s| String::from(&**s))), Some("answer".to_owned()));
            js.enter(|_| clear());
        });
    }

    fn page(dialogs: &Arc<Dialogs>, text: String) -> String {
        let adopted = dialogs.clone();
        crate::host::j8web::test_page(&[("dialog", DIALOG)], move || adopt(adopted), |eval| eval(&text))
    }

    #[test]
    fn a_page_cannot_take_the_answer_to_a_dialog_another_page_opened() {
        let (asker, thief) = (Arc::new(Dialogs::default()), Arc::new(Dialogs::default()));
        let token: u32 = page(&asker, "dialog.token()".into()).parse().unwrap();
        asker.answer(token, r#"{"accept":true,"text":"secret"}"#.into());
        let stolen = page(&thief, format!("try {{ String(dialog.wait({token})) }} catch (error) {{ 'refused' }}"));
        assert_eq!(stolen, "refused", "another page waited on the token and got the answer");
        thief.answer(token, r#"{"accept":false}"#.into());
        assert!(lock(&thief.given).answers.is_empty(), "an answer for a dialog the page did not open is dropped");
        assert_eq!(asker.wait(token, &AtomicBool::new(true)).unwrap().as_deref(), Some(r#"{"accept":true,"text":"secret"}"#));
    }

    #[test]
    fn an_answer_reaches_only_its_own_token() {
        let dialogs = Dialogs::default();
        let stopping = AtomicBool::new(true);
        let (four, five) = (dialogs.issue(), dialogs.issue());
        dialogs.answer(five, "five".into());
        assert_eq!(dialogs.wait(four, &stopping).unwrap(), None);
        assert_eq!(dialogs.wait(five, &stopping).unwrap().as_deref(), Some("five"));
        assert!(dialogs.wait(five, &stopping).is_err(), "a dialog is answered once");
        assert!(dialogs.wait(77, &stopping).is_err(), "a token never issued is refused");
    }
}
