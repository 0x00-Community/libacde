mod webs;

use std::num::NonZeroUsize;
use std::time::Duration;

use j8::frame::{Error as JsError, JsObject, Platform, Pool, Scope, Task, Value};
use j8::platform::DefaultPlatform;

use crate::host::bundle::J8_LAUNCHER_URL;
use crate::host::j8web::natives::HostNatives;
use crate::host::j8web::tasks::{self, TaskNatives};
use crate::host::j8web::{self, dom};
use crate::host::modules::Loader;
use crate::host::sys::{self, Entry, FileLoader};
use crate::runtime::time_zone::LocalZone;

j8::runtime! {
    J8Launcher {
        natives: [HostNatives, TaskNatives],
    }
}

struct Files(DefaultPlatform, LocalZone);

impl Pool for Files {
    fn threads(&self) -> usize {
        self.0.threads()
    }

    fn run(&self, jobs: Vec<Task<'_>>) {
        self.0.run(jobs);
    }
}

impl Platform for Files {
    fn now(&self) -> Duration {
        self.0.now()
    }

    fn wall_clock(&self) -> Duration {
        self.0.wall_clock()
    }

    fn time_zone(&self) -> Option<String> {
        Some(self.1.get())
    }

    fn load_module(&self, a: &mut Scope<'_, '_>, referrer: &str, specifier: &str) -> Result<(String, String), JsError> {
        FileLoader.resolve(specifier, referrer).and_then(|url| FileLoader.load(&url).map(|text| (url, text)))
            .map_err(|message| a.throw(j8::frame::ErrorKind::Type, &message))
    }

    fn print(&self, line: &str) {
        log::info!(target: "js", "{line}");
    }

    fn unhandled_rejection<'scope>(&self, scope: &mut Scope<'scope, '_>, promise: JsObject<'scope>, reason: Value<'scope>) {
        tasks::rejected(scope, promise, reason);
    }
}

fn script_url(file: &str) -> Result<String, String> {
    let path = std::fs::canonicalize(file).map_err(|e| format!("{file}: {e}"))?;
    url::Url::from_file_path(&path).map(String::from).map_err(|()| format!("{file}: not an absolute path"))
}

fn install(a: &mut Scope<'_, '_>, argv: &[String], platform: crate::host::platform::Shared, script: Option<String>) -> Result<(), JsError> {
    let tables: Vec<_> = sys::tables().into_iter().chain(sys::launcher_tables()).chain([webs::WEBS]).collect();
    j8web::install_sys(a, platform.clone(), &tables, sys::values(argv))?;
    j8web::natives::trust_log_targets();
    j8web::natives::install_tables(a);
    let natives = j8::Glue::natives(a);
    let native = crate::napi::open(a)?;
    if let Some(object) = native.as_object() {
        dom::set_values(a, object, platform.exports())?;
    }
    a.set_named(natives.into(), "native", native)?;
    if let Some(script) = script {
        let script = a.string(&script);
        a.set_named(natives.into(), "script", script.into())?;
    }
    j8web::seal(a)
}

fn launch(argv: &[String], platform: crate::host::platform::Shared, script: Option<String>) -> Result<i32, String> {
    let files = J8Launcher::platform(Files(DefaultPlatform::default(), LocalZone::new()));
    j8::EventLoopSet::scope(&files, NonZeroUsize::MIN, |set| {
        let rt = J8Launcher::runtime(set, j8::executor::Executor::default()).map_err(|e| format!("j8: {e}"))?;
        let argv = argv.to_vec();
        if rt.enter(move |a| install(a, &argv, platform, script)).is_err() {
            return Err(format!("j8: the launcher natives: {}", rt.exception_text()));
        }
        let source = crate::host::bundle::source(J8_LAUNCHER_URL).unwrap_or_default();
        let ran = match rt.boot_module(&source, J8_LAUNCHER_URL).and_then(|_| rt.run_until_idle()) {
            Ok(()) | Err(j8::frame::Error::Terminated) => Ok(()),
            Err(j8::frame::Error::Exception | j8::frame::Error::Parked(_)) => Err(format!("j8: uncaught {}", rt.exception_text())),
            Err(e) => Err(format!("j8: {e}")),
        };
        let code = rt.enter(|_| {
            let code = tasks::exit_code();
            crate::host::app_backend::stop_all();
            webs::clear();
            tasks::clear();
            code
        });
        ran.map(|()| code.unwrap_or(0))
    })
}

pub(crate) fn run(entry: Entry, args: &[String], platform: crate::host::platform::Shared) -> i32 {
    let script = match entry {
        Entry::Script(file) => match script_url(&file) {
            Ok(url) => Some(url),
            Err(e) => {
                log::error!("{e}");
                return 1;
            }
        },
        Entry::Broker => None,
    };
    launch(args, platform, script).unwrap_or_else(|e| {
        log::error!("launcher: {e}");
        1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(name: &str) -> i32 {
        script_args(name, &[])
    }

    fn script_args(name: &str, args: &[String]) -> i32 {
        let path = format!("{}/tests/fixtures/launcher/{name}", env!("CARGO_MANIFEST_DIR"));
        run(Entry::Script(path), args, std::sync::Arc::new(crate::host::platform::Headless))
    }

    #[test]
    fn a_refed_timer_armed_by_a_nested_await_keeps_the_launcher_alive() {
        assert_eq!(script("nested-timers.mjs"), 42);
    }

    #[test]
    fn an_unrefed_timer_alone_does_not_keep_the_launcher_alive() {
        assert_eq!(script("unref-timer.mjs"), 0);
    }

    #[test]
    fn an_uncaught_entry_error_sets_the_launcher_exit_code() {
        for mode in ["throw", "reject", "syntax"] {
            assert_eq!(script_args("exit-status.mjs", &[mode.into()]), 1, "{mode}");
        }
        assert_eq!(script("invalid-syntax.mjs"), 1);
    }

    #[test]
    fn unhandled_async_entry_errors_set_the_launcher_exit_code() {
        for mode in ["unhandled", "timer-throw", "timer-reject"] {
            assert_eq!(script_args("exit-status.mjs", &[mode.into()]), 1, "{mode}");
        }
    }

    #[test]
    fn successful_entries_and_explicit_exit_codes_keep_their_status() {
        for mode in ["normal", "caught", "caught-microtask"] {
            assert_eq!(script_args("exit-status.mjs", &[mode.into()]), 0, "{mode}");
        }
        for mode in ["exit", "timer-exit"] {
            assert_eq!(script_args("exit-status.mjs", &[mode.into()]), 42, "{mode}");
        }
    }

    #[test]
    fn the_launcher_has_no_native_that_opens_a_paste_in_a_page() {
        assert_eq!(script("no-paste.mjs"), 0);
    }
}
