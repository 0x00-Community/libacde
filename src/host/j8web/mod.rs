mod dom;
mod grants;
mod modules;
mod natives;
mod spawn;
mod tasks;
mod worker;

use std::cell::RefCell;
use std::num::NonZeroUsize;

pub(crate) use spawn::spawn_web;

pub(crate) struct Start {
    pub name: String,
    pub init: String,
    pub env: Vec<(String, String)>,
    pub mailbox: spawn::Mailbox,
    pub upstream: Option<spawn::Upstream>,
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
    j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
        let rt = J8Web::runtime(set, j8::executor::Executor::default()).map_err(|e| format!("j8: {e}"))?;
        rt.enter(move |a| {
            let mut start = start;
            start.stats.adopt();
            let grants = start.grants.take();
            modules::adopt(sources);
            spawn::adopt(start.mailbox.clone(), start.upstream.take());
            spawn::install(a);
            worker::install(a);
            crate::host::rt::name_page(Some(start.name.clone()));
            START.with(|s| *s.borrow_mut() = Some(start));
            if let Some(grants) = grants {
                grants::install(a, grants);
            }
        });
        let source = crate::host::bundle::source(crate::host::bundle::J8_URL).unwrap_or_default();
        let ran = rt.eval_module(&source, crate::host::bundle::J8_URL).and_then(|_| rt.run_until_idle());
        let ended = match ran {
            Ok(()) => Ok(()),
            Err(j8::frame::Error::Exception | j8::frame::Error::Parked(_)) => Err(format!("j8: uncaught {}", rt.exception_text())),
            Err(e) => Err(format!("j8: {e}")),
        };
        rt.enter(|_| {
            worker::clear();
            dom::clear();
            modules::clear();
            spawn::clear();
            tasks::clear();
            grants::clear();
            START.with(|s| s.borrow_mut().take());
            crate::host::rt::name_page(None);
        });
        ended
    })
}
