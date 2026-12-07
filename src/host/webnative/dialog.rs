use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::Duration;

use super::surface::lock;
use crate::host::binding::Value;

const LOOK_AGAIN: Duration = Duration::from_millis(100);

#[derive(Default)]
struct Answers {
    given: Mutex<Given>,
    arrived: Condvar,
}

#[derive(Default)]
struct Given {
    answers: HashMap<u32, String>,
    abandoned: HashSet<u32>,
}

impl Answers {
    fn wait(&self, token: u32, stopping: &AtomicBool) -> Option<String> {
        let mut given = lock(&self.given);
        loop {
            if let Some(answer) = given.answers.remove(&token) {
                return Some(answer);
            }
            if stopping.load(Ordering::SeqCst) {
                given.abandoned.insert(token);
                return None;
            }
            given = match self.arrived.wait_timeout(given, LOOK_AGAIN) {
                Ok((given, _)) => given,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
    }

    fn answer(&self, token: u32, answer: String) {
        let mut given = lock(&self.given);
        if !given.abandoned.remove(&token) {
            given.answers.insert(token, answer);
        }
        drop(given);
        self.arrived.notify_all();
    }
}

static ANSWERS: LazyLock<Answers> = LazyLock::new(Answers::default);
static NEXT: AtomicU32 = AtomicU32::new(1);

thread_local! {
    static STOPPING: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

pub(crate) fn watch_stopping(stopping: Arc<AtomicBool>) {
    STOPPING.with(|s| *s.borrow_mut() = Some(stopping));
}

/// the stopping flag of the page running on this thread; `None` off a page's thread
pub(crate) fn page_stopping() -> Option<Arc<AtomicBool>> {
    STOPPING.with(|s| s.borrow().clone())
}

fn wait_idle(token: u32) -> Option<String> {
    let stopping = STOPPING.with(|s| s.borrow().clone()).unwrap_or_default();
    idle(|| ANSWERS.wait(token, &stopping))
}


fn idle<T>(wait: impl FnOnce() -> T) -> T {
    wait()
}

crate::host::binding::natives! { pub(crate) DIALOG:
    "token" => fn dialog_token(args) {
        Ok(NEXT.fetch_add(1, Ordering::Relaxed).into())
    }
    "wait" => fn dialog_wait(args) {
        let token = args.u32(0);
        Ok(wait_idle(token).into())
    }
}

crate::host::binding::natives! { pub(crate) DIALOG_ANSWER:
    "dialogAnswer" => fn dialog_answer(args) {
        let (token, answer) = (args.u32(0), args.string(1));
        ANSWERS.answer(token, answer);
        Ok(Value::Undefined)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_wait_ends_with_the_answer_given_before_or_after_it() {
        let answers = Arc::new(Answers::default());
        let stopping = AtomicBool::new(false);
        answers.answer(1, "early".into());
        assert_eq!(answers.wait(1, &stopping).as_deref(), Some("early"));
        let late = answers.clone();
        let giver = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            late.answer(2, r#"{"accept":true}"#.into());
        });
        assert_eq!(answers.wait(2, &stopping).as_deref(), Some(r#"{"accept":true}"#));
        giver.join().unwrap();
    }

    #[test]
    fn a_stopping_web_stops_waiting_without_an_answer() {
        let answers = Arc::new(Answers::default());
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            stop.store(true, Ordering::SeqCst);
        });
        let started = Instant::now();
        assert_eq!(answers.wait(3, &stopping), None);
        assert!(started.elapsed() < Duration::from_secs(1), "it looks again at least every 100 ms");
        stopper.join().unwrap();
        answers.answer(3, "{}".into());
        let given = lock(&answers.given);
        assert!(given.answers.is_empty() && given.abandoned.is_empty(), "a late answer to a stopped page is dropped, not kept");
    }

    #[test]
    fn a_j8_dialog_wait_returns_the_host_answer() {
        use j8::frame::{CodeKind, ScriptKind, Source};

        let platform = j8::platform::DefaultPlatform::default();
        j8::EventLoopSet::scope(&platform, std::num::NonZeroUsize::MIN, |set| {
            let js = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            js.enter(|a| {
                let dialog = a.object();
                crate::host::j8web::dom::install(a, dialog, DIALOG).unwrap();
                let global = a.eval_code("globalThis", CodeKind::Eval).unwrap();
                a.set_named(global, "dialog", dialog.into()).unwrap();
            });
            let token = js.eval(&Source { text: "var token = dialog.token(); token", file: "dialog.js" }, ScriptKind::Classic).unwrap();
            let token = js.enter(|a| a.local(&token).as_number()).unwrap() as u32;
            let waiting = js.submit(
                &Source { text: "JSON.parse(dialog.wait(token)).text", file: "dialog.js" },
                ScriptKind::Classic,
            );
            ANSWERS.answer(token, r#"{"accept":true,"text":"answer"}"#.into());
            let value = js.wait(waiting).unwrap();
            assert_eq!(js.enter(|a| a.local(&value).as_string().map(|s| String::from(&**s))), Some("answer".to_owned()));
        });
    }

    #[test]
    fn an_answer_reaches_only_its_own_token() {
        let answers = Answers::default();
        let stopping = AtomicBool::new(true);
        answers.answer(5, "five".into());
        assert_eq!(answers.wait(4, &stopping), None);
        assert_eq!(answers.wait(5, &stopping).as_deref(), Some("five"));
    }
}
