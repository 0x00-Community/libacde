use std::cell::RefCell;
use std::sync::Arc;

use crate::host::binding::{Args, Error, ErrorKind, Hold, Slab, Value};
use crate::host::j8web;
use crate::host::j8web::spawn::{Inbox, Mailbox, Stats, Stop};

struct Page {
    mailbox: Mailbox,
    dialogs: Arc<crate::host::webnative::Dialogs>,
    user: Arc<crate::host::activation::User>,
    stats: Arc<Stats>,
    branch: Arc<crate::host::family::Branch>,
    _hold: Hold,
}

thread_local! {
    static PAGES: RefCell<Slab<Page>> = RefCell::default();
}

fn page<R>(args: &mut dyn Args, f: impl FnOnce(&Page) -> R) -> Option<R> {
    let id = args.u32(0);
    PAGES.with(|p| p.borrow().get(&id).map(f))
}

fn env_of(env: Option<serde_json::Value>) -> Vec<(String, String)> {
    let Some(serde_json::Value::Object(fields)) = env else { return Vec::new() };
    fields.into_iter().filter_map(|(key, value)| value.as_str().map(|value| (key, value.to_owned()))).collect()
}

fn page_heap(family: &crate::host::family::Family, heap_mb: Option<usize>) -> Option<crate::host::worker::HeapShare> {
    let mb = heap_mb?;
    family.heap().map(|budget| crate::host::worker::HeapShare::seated(budget, mb.saturating_mul(1 << 20), Some(mb)))
}

fn spawn(args: &mut dyn Args) -> Result<Value, Error> {
    let name = args.string(0);
    let init = args.json(1).filter(serde_json::Value::is_object).ok_or_else(|| Error::new(ErrorKind::Type, "spawnWeb: init is not an object"))?;
    let heap_mb = Some(args.f64(2)).filter(|mb| mb.is_finite() && *mb >= 1.0).map(|mb| mb as usize);
    let env = env_of(args.json(3));
    let (Some(on_message), Some(on_exit)) = (args.callback(4), args.callback(5)) else {
        return Err(Error::new(ErrorKind::Type, "spawnWeb: onMessage and onExit must be functions"));
    };
    let grants = crate::host::web::grants_of(&init, &args.json(6).unwrap_or_default());
    let (dialogs, user) = (grants.dialogs.clone(), grants.user.clone());
    let platform = crate::host::sys::platform()?;
    let (mailbox, stats, stop) = (Mailbox::default(), Arc::new(Stats::default()), Arc::new(Stop::default()));
    let id = PAGES.with(|p| p.borrow_mut().next_id());
    let family = crate::host::family::Family::of(grants.seal.clone().unwrap_or_else(|| Arc::from(format!("page:{name}"))), heap_mb);
    let branch = {
        let (stop, mailbox) = (stop.clone(), mailbox.clone());
        crate::host::family::Branch::root(move || stop.kill(&mailbox))
    };
    let entitled = j8web::entitled::Entitled::launched(&init);
    let origin = crate::host::origin::Realm::window(&init).held();
    let start = j8web::Start {
        name,
        init: entitled.shown(init),
        env,
        mailbox: mailbox.clone(),
        upstream: Some(on_message),
        platform,
        grants: Some(grants),
        stats: stats.clone(),
        stop: stop.clone(),
        heap_mb,
        sys: true,
        entitled,
        origin,
        kin: Some(crate::host::family::Kin { heap: page_heap(&family, heap_mb), family, branch: branch.clone(), seat: None }),
    };
    let ended = move |code: i32, reason: Option<String>| {
        let gone = move || {
            let page = PAGES.with(|p| p.borrow_mut().remove(&id));
            drop(page);
            Some(vec![code.into(), reason.map_or(Value::Null, Value::from)])
        };
        on_exit.call_with(gone, || ());
    };
    j8web::spawn::start(start, ended).map_err(|e| Error::new(ErrorKind::Error, format!("spawnWeb: {e}")))?;
    let hold = args.hold();
    PAGES.with(|p| p.borrow_mut().insert(id, Page { mailbox, dialogs, user, stats, branch, _hold: hold }));
    Ok(id.into())
}

pub(super) fn clear() {
    let pages = PAGES.with(|p| std::mem::take(&mut *p.borrow_mut()));
    for page in pages.values() {
        Inbox::close(&page.mailbox);
    }
}

crate::host::binding::natives! { pub(super) WEBS:
    "spawnWeb" => fn spawn_web(args) { spawn(args) }
    "postWeb" => fn post_web(args) {
        let message = args.bytes(1).unwrap_or_default();
        page(args, |p| Inbox::deliver(&p.mailbox, vec![message.into()]));
        Ok(Value::Undefined)
    }
    "dialogAnswer" => fn dialog_answer(args) {
        let (token, answer) = (args.u32(1), args.string(2));
        page(args, |p| p.dialogs.answer(token, answer));
        Ok(Value::Undefined)
    }
    "activateWeb" => fn activate_web(args) {
        page(args, |p| p.user.grant());
        Ok(Value::Undefined)
    }
    "takeDrop" => fn take_drop(args) {
        Ok(page(args, |p| p.user.take_drop()).flatten().map_or(Value::Null, Value::from))
    }
    "terminateWeb" => fn terminate_web(args) {
        page(args, |p| p.branch.cut());
        Ok(Value::Undefined)
    }
    "webBusyMs" => fn web_busy_ms(args) { Ok(page(args, |p| p.stats.busy_ms()).unwrap_or(0.0).into()) }
    "webCpuMs" => fn web_cpu_ms(args) { Ok(page(args, |p| p.stats.cpu_ms()).unwrap_or(0.0).into()) }
}
