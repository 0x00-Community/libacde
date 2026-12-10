pub(crate) mod dom;
pub(crate) mod entitled;
mod grants;
pub(crate) mod modules;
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
    pub stop: std::sync::Arc<spawn::Stop>,
    pub heap_mb: Option<usize>,
    pub sys: bool,
    pub entitled: entitled::Entitled,
    pub origin: crate::host::origin::Held,
    pub kin: Option<crate::host::family::Kin>,
}

thread_local! {
    static START: RefCell<Option<Start>> = const { RefCell::new(None) };
}

fn with_start<R>(f: impl FnOnce(&Start) -> R) -> Option<R> {
    START.with(|s| s.borrow().as_ref().map(f))
}

pub(crate) fn heap_mb() -> Option<usize> {
    with_start(|s| s.heap_mb).flatten()
}

j8::runtime! {
    J8Web {
        natives: [dom::DomNatives, natives::HostNatives, tasks::TaskNatives],
    }
}

pub(crate) fn seal(a: &mut j8::frame::Scope<'_, '_>) -> Result<(), j8::frame::Error> {
    let natives = j8::Glue::natives(a);
    j8::Glue::seal(a, natives)
}

pub(crate) fn install_sys(
    a: &mut j8::frame::Scope<'_, '_>,
    platform: crate::host::platform::Shared,
    tables: &[&'static crate::host::binding::Table],
    values: crate::host::binding::Values,
) -> Result<(), j8::frame::Error> {
    crate::host::sys::adopt(platform);
    let natives = j8::Glue::natives(a);
    let sys = a.object();
    for &table in tables {
        dom::install(a, sys, table)?;
    }
    dom::set_values(a, sys, values)?;
    a.set_named(natives.into(), "sys", sys.into())
}

fn uncaught(js: &j8::EventLoop<'_>) -> String {
    js.enter(|a| {
        let thrown = a.take_exception();
        let text = a.stack_text(thrown).map(|text| String::from(&**text));
        text.unwrap_or_else(|_| {
            _ = a.take_exception();
            "<ToString threw>".to_owned()
        })
    })
}

pub(super) fn join_pool(share: &crate::host::worker::HeapShare, js: &j8::EventLoop<'_>) {
    let reclaimer = js.reclaimer();
    let handle = js.handle();
    let waiting = handle.clone();
    share.join(
        std::sync::Arc::new(move |answer| reclaimer.collect(answer)),
        std::sync::Arc::new(move || handle.is_terminating()),
        std::sync::Arc::new(move |wake, wait: &mut dyn FnMut()| waiting.waiting(wake, wait)),
    );
}

fn limit_heap(js: &j8::EventLoop<'_>, start: &Start, shared: Option<crate::host::worker::HeapShare>) {
    let Some(mb) = start.heap_mb else { return };
    let (name, stop, mailbox) = (start.name.clone(), start.stop.clone(), start.mailbox.clone());
    let Some(shared) = shared else {
        let over = move |current: usize, _initial: usize| {
            if stop.out_of_memory(&mailbox) {
                log::error!("[{name}] the page went over its {mb} MB heap and is stopped");
            }
            current
        };
        js.set_heap_limit(NonZeroUsize::new(mb.saturating_mul(1 << 20)), Some(Box::new(over)));
        return;
    };
    let shared = std::sync::Arc::new(shared);
    join_pool(&shared, js);
    let first = NonZeroUsize::new(shared.bytes());
    let rooms = shared.clone();
    let over = move |current: usize, _initial: usize| {
        shared.grow(current).unwrap_or_else(|| {
            if stop.out_of_memory(&mailbox) {
                log::error!("[{name}] the page went over its {mb} MB heap or its app's shared heap and is stopped");
            }
            current
        })
    };
    js.set_heap_limit(first, Some(Box::new(over)));
    js.set_heap_room(Some(Box::new(move |held: usize, want: usize| rooms.room(held, want))));
}

fn adopt(a: &mut j8::frame::Scope<'_, '_>, mut start: Start, sources: std::sync::Arc<std::sync::Mutex<modules::Sources>>) {
    start.stats.adopt();
    if let Some(kin) = start.kin.take() {
        crate::host::family::adopt(kin.family, kin.branch);
    }
    let grants = start.grants.take();
    modules::adopt(sources);
    crate::host::dom::adopt_resources(start.entitled.resources.clone());
    crate::host::dom::adopt_package(start.entitled.package.clone());
    crate::host::schemes::adopt(&start.entitled.schemes, start.entitled.serves_schemes);
    spawn::adopt(start.mailbox.clone(), start.upstream.take());
    spawn::install(a);
    worker::install(a, start.heap_mb);
    natives::install_tables(a);
    natives::install_document(a);
    if !start.sys {
        crate::host::sys::adopt(start.platform.clone());
    } else if install_sys(a, start.platform.clone(), &crate::host::sys::page_tables(), crate::host::sys::page_values()).is_err() {
        _ = a.take_exception();
        log::error!("j8: the sys natives could not be installed");
    }
    crate::host::rt::name_page(Some(start.name.clone()));
    crate::host::origin::adopt(start.origin.clone());
    start.platform.started();
    crate::host::webnative::watch_stopping(start.stop.stopping());
    START.with(|s| *s.borrow_mut() = Some(start));
    if let Some(grants) = grants {
        grants::install(a, grants);
    }
}

pub(crate) fn run(mut start: Start) -> Result<(), String> {
    let sources = modules::Sources::of(start.entitled.resources.clone());
    let platform = J8Web::platform(modules::WebPlatform::new(sources.clone()));
    let hook = j8side::Hook;
    let bell = crate::runtime::dev_mode().then(j8side::Bell::new);
    j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
        let executor = j8::executor::Executor::default();
        let js = set.spawn(if bell.is_some() { executor.with_debugger(&hook) } else { executor }, &j8::builtins::Builtins);
        let source = crate::host::bundle::source(crate::host::bundle::J8_URL).unwrap_or_default();
        start.stop.adopt(js.handle());
        let shared = start.kin.as_mut().and_then(|kin| kin.heap.take());
        limit_heap(&js, &start, shared);
        std::thread::scope(|threads| {
            if let Some(bell) = &bell {
                let interrupter = js.interrupter();
                let forward = std::thread::Builder::new().name("acde-j8-devtools".into()).spawn_scoped(threads, move || bell.forward(&interrupter));
                if let Err(e) = forward {
                    log::error!("j8: the devtools thread did not start: {e}");
                }
            }
            let inspector_isolate = js.handle();
            let sealed = js.enter(|a| {
                <J8Web as j8::Host>::install(a);
                if let Some(bell) = &bell {
                    j8side::start(a, &start.name, std::sync::Arc::clone(bell), inspector_isolate);
                    j8side::script(crate::host::bundle::J8_URL, &source);
                }
                adopt(a, start, sources);
                seal(a)
            });
            let page = j8::frame::Source { text: &source, file: crate::host::bundle::J8_URL };
            let ran = sealed.and_then(|()| js.eval(&page, j8::frame::ScriptKind::Entry)).and_then(|_| js.run());
            let ended = match ran {
                Ok(()) => Ok(()),
                Err(j8::frame::Error::Exception | j8::frame::Error::Parked(_)) => Err(format!("j8: uncaught {}", uncaught(&js))),
                Err(e) => Err(format!("j8: {e}")),
            };
            js.enter(|_| {
                j8side::stop();
                worker::clear();
                dom::clear();
                modules::clear();
                spawn::clear();
                tasks::clear();
                grants::clear();
                START.with(|s| s.borrow_mut().take());
                crate::host::origin::clear();
                crate::host::family::clear();
                crate::host::rt::name_page(None);
            });
            if let Some(bell) = &bell {
                bell.close();
            }
            ended
        })
    })
}

#[cfg(test)]
pub(crate) fn test_page<R>(
    tables: &[(&str, &'static crate::host::binding::Table)],
    setup: impl FnOnce() + Send,
    run: impl FnOnce(&dyn Fn(&str) -> String) -> R,
) -> R {
    use j8::frame::{CodeKind, ScriptKind, Source};

    let platform = J8Web::platform(modules::WebPlatform::new(modules::Sources::of(Vec::new())));
    j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
        let js = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
        js.enter(|a| {
            <J8Web as j8::Host>::install(a);
            let global = a.eval_code("globalThis", CodeKind::Eval).expect("the global object");
            for &(name, table) in tables {
                let object = a.object();
                dom::install(a, object, table).expect("the natives were installed");
                a.set_named(global, name, object.into()).expect("the natives were named");
            }
            setup();
        });
        let eval = |text: &str| {
            let value = js.eval(&Source { text, file: "test-page.js" }, ScriptKind::Classic).expect("the script ran");
            js.enter(|a| {
                let value = a.local(&value);
                a.text_of(value).map(|text| text.to_string()).unwrap_or_default()
            })
        };
        run(&eval)
    })
}

#[cfg(test)]
mod tests {
    use j8::frame::{ScriptKind, Source};
    use std::num::NonZeroUsize;

    fn sys_seen_by_the_entry(tables: &[&'static crate::host::binding::Table]) -> String {
        let platform = super::J8Web::platform(super::modules::WebPlatform::new(super::modules::Sources::of(Vec::new())));
        j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
            let js = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            let sealed = js.enter(|a| {
                <super::J8Web as j8::Host>::install(a);
                super::install_sys(a, std::sync::Arc::new(crate::host::platform::Headless), tables, crate::host::sys::page_values())?;
                super::seal(a)
            });
            sealed.expect("the sys natives were installed");
            let text = "export default function (n) { globalThis.seen = [Object.isFrozen(n.sys), ...Object.keys(n.sys).sort()].join() }";
            js.eval(&Source { text, file: "http://acde.local/entry.mjs" }, ScriptKind::Entry).expect("the entry ran");
            let seen = js.eval(&Source { text: "seen", file: "seen.js" }, ScriptKind::Classic).expect("the entry left its answer");
            js.enter(|a| {
                let seen = a.local(&seen);
                a.text_of(seen).map(|text| text.to_string()).unwrap_or_default()
            })
        })
    }

    #[test]
    fn no_native_table_an_entry_gets_looks_up_object_prototype() {
        let platform = super::J8Web::platform(super::modules::WebPlatform::new(super::modules::Sources::of(Vec::new())));
        let seen = j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
            let js = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            js.enter(|a| {
                <super::J8Web as j8::Host>::install(a);
                super::seal(a)
            })
            .expect("the natives were sealed");
            let text = "export default function (n) {
                Object.defineProperty(Object.prototype, 'planted', { get() { globalThis.caught = (globalThis.caught ?? 0) + 1 }, configurable: true })
                const tables = Reflect.ownKeys(n).map((k) => n[k]).filter((t) => t !== null && typeof t === 'object')
                tables.forEach((t) => t.planted)
                n.planted
                globalThis.seen = [tables.length > 0, tables.every((t) => Object.getPrototypeOf(t) === null), globalThis.caught ?? 0].join()
            }";
            js.eval(&Source { text, file: "http://acde.local/entry.mjs" }, ScriptKind::Entry).expect("the entry ran");
            let seen = js.eval(&Source { text: "seen", file: "seen.js" }, ScriptKind::Classic).expect("the entry left its answer");
            js.enter(|a| {
                let seen = a.local(&seen);
                a.text_of(seen).map(|text| text.to_string()).unwrap_or_default()
            })
        });
        assert_eq!(seen, "true,true,0");
    }

    #[test]
    fn a_page_entry_gets_a_frozen_sys_with_only_the_page_natives() {
        let mut expected = vec!["mimeDatabase", "platform"];
        #[cfg(windows)]
        expected.push("contentType");
        expected.sort_unstable();
        assert_eq!(sys_seen_by_the_entry(&crate::host::sys::page_tables()), format!("true,{}", expected.join(",")));
    }
}

#[cfg(test)]
#[path = "../tests/page_reads.rs"]
mod page_reads;
