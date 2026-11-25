mod webs;

use std::num::NonZeroUsize;
use std::time::Duration;

use j8::frame::{Error as JsError, JsObject, Platform, Pool, Scope, Task, Value};
use j8::platform::DefaultPlatform;

use crate::host::bundle::J8_LAUNCHER_URL;
use crate::host::j8web::dom;
use crate::host::j8web::natives::HostNatives;
use crate::host::j8web::tasks::{self, TaskNatives};
use crate::host::modules::Loader;
use crate::host::sys::{self, Entry, FileLoader};

j8::runtime! {
    J8Launcher {
        natives: [HostNatives, TaskNatives],
    }
}

struct Files(DefaultPlatform);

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

    fn load_module(&self, referrer: &str, specifier: &str) -> Option<(String, String)> {
        let loaded = FileLoader.resolve(specifier, referrer).and_then(|url| FileLoader.load(&url).map(|text| (url, text)));
        loaded.inspect_err(|e| log::warn!(target: "js", "{e}")).ok()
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
    tasks::end_when_idle();
    sys::adopt(platform.clone());
    let natives = j8::Glue::natives(a);
    let system = a.object();
    for table in sys::tables().into_iter().chain(sys::launcher_tables()).chain([webs::WEBS]) {
        dom::install(a, system, table)?;
    }
    dom::set_values(a, system, sys::values(argv))?;
    a.set_named(natives.into(), "sys", system.into())?;
    let native = crate::napi::open(a)?;
    if let Some(object) = native.as_object() {
        dom::set_values(a, object, platform.exports())?;
    }
    a.set_named(natives.into(), "native", native)?;
    if let Some(script) = script {
        let script = a.string(&script);
        a.set_named(natives.into(), "script", script.into())?;
    }
    Ok(())
}

fn launch(argv: &[String], platform: crate::host::platform::Shared, script: Option<String>) -> Result<i32, String> {
    let files = J8Launcher::platform(Files(DefaultPlatform::default()));
    j8::EventLoopSet::scope(&files, NonZeroUsize::MIN, |set| {
        let rt = J8Launcher::runtime(set, j8::executor::Executor::default()).map_err(|e| format!("j8: {e}"))?;
        let argv = argv.to_vec();
        if rt.enter(move |a| install(a, &argv, platform, script)).is_err() {
            return Err(format!("j8: the launcher natives: {}", rt.exception_text()));
        }
        let source = crate::host::bundle::source(J8_LAUNCHER_URL).unwrap_or_default();
        let ran = match rt.eval_module(&source, J8_LAUNCHER_URL).and_then(|_| rt.run_until_idle()) {
            Ok(()) | Err(j8::frame::Error::Terminated) => Ok(()),
            Err(j8::frame::Error::Exception | j8::frame::Error::Parked(_)) => Err(format!("j8: uncaught {}", rt.exception_text())),
            Err(e) => Err(format!("j8: {e}")),
        };
        let code = rt.enter(|_| {
            let code = tasks::exit_code();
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
