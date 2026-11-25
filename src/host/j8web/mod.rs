pub(crate) mod dom;
mod grants;
mod modules;
pub(crate) mod natives;
pub(crate) mod spawn;
pub(crate) mod tasks;
mod worker;

use std::cell::RefCell;
use std::num::NonZeroUsize;

use crate::host::inspector::j8side;

pub(crate) struct Start {
    pub name: String,
    pub init: String,
    pub env: Vec<(String, String)>,
    pub mailbox: spawn::Mailbox,
    pub upstream: Option<crate::host::binding::Callback>,
    pub platform: crate::host::platform::Shared,
    pub grants: Option<crate::host::web::Grants>,
    pub stats: std::sync::Arc<spawn::Stats>,
}

thread_local! {
    static START: RefCell<Option<Start>> = const { RefCell::new(None) };
}

fn with_start<R>(f: impl FnOnce(&Start) -> R) -> Option<R> {
    START.with(|s| s.borrow().as_ref().map(f))
}

j8::runtime! {
    J8Web {
        natives: [dom::DomNatives, natives::HostNatives, tasks::TaskNatives],
    }
}

pub(crate) fn run(start: Start) -> Result<(), String> {
    let sources = modules::Sources::of(Vec::new());
    let platform = J8Web::platform(modules::WebPlatform::new(sources.clone()));
    let hook = j8side::Hook;
    let bell = crate::runtime::dev_mode().then(j8side::Bell::new);
    j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
        let executor = j8::executor::Executor::default();
        let rt = J8Web::runtime(set, if bell.is_some() { executor.with_debugger(&hook) } else { executor }).map_err(|e| format!("j8: {e}"))?;
        let source = crate::host::bundle::source(crate::host::bundle::J8_URL).unwrap_or_default();
        std::thread::scope(|threads| {
            if let Some(bell) = &bell {
                let interrupter = rt.interrupter();
                let forward = std::thread::Builder::new().name("acde-j8-devtools".into()).spawn_scoped(threads, move || bell.forward(&interrupter));
                if let Err(e) = forward {
                    log::error!("j8: the devtools thread did not start: {e}");
                }
            }
            rt.enter(|a| {
                let mut start = start;
                start.stats.adopt();
                if let Some(bell) = &bell {
                    j8side::start(&start.name, std::sync::Arc::clone(bell));
                    j8side::script(crate::host::bundle::J8_URL, &source);
                }
                let grants = start.grants.take();
                modules::adopt(sources);
                spawn::adopt(start.mailbox.clone(), start.upstream.take());
                spawn::install(a);
                worker::install(a);
                natives::install_tables(a);
                crate::host::rt::name_page(Some(start.name.clone()));
                START.with(|s| *s.borrow_mut() = Some(start));
                if let Some(grants) = grants {
                    grants::install(a, grants);
                }
            });
            let ran = rt.eval_module(&source, crate::host::bundle::J8_URL).and_then(|_| rt.run_until_idle());
            let ended = match ran {
                Ok(()) => Ok(()),
                Err(j8::frame::Error::Exception | j8::frame::Error::Parked(_)) => Err(format!("j8: uncaught {}", rt.exception_text())),
                Err(e) => Err(format!("j8: {e}")),
            };
            rt.enter(|_| {
                j8side::stop();
                worker::clear();
                dom::clear();
                modules::clear();
                spawn::clear();
                tasks::clear();
                grants::clear();
                START.with(|s| s.borrow_mut().take());
                crate::host::rt::name_page(None);
            });
            if let Some(bell) = &bell {
                bell.close();
            }
            ended
        })
    })
}
