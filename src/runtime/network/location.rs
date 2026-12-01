use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use napi::Result;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_core_foundation::{CFRetained, CFRunLoop, CFRunLoopSource, CFRunLoopSourceContext, kCFRunLoopDefaultMode};
use objc2_core_location::{CLAuthorizationStatus, CLLocationManager, CLLocationManagerDelegate};
use objc2_foundation::{NSBundle, NSObject, NSObjectProtocol, ns_string};

use crate::runtime::failure;
use crate::runtime::sync::Locked;

const READ: Duration = Duration::from_secs(2);
const USER_ANSWER: Duration = Duration::from_secs(120);
const RECHECK: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Authorization {
    Undetermined,
    Granted,
    Denied,
}

impl Authorization {
    fn of(status: CLAuthorizationStatus, services: bool) -> Self {
        if !services {
            return Self::Denied;
        }
        match status {
            CLAuthorizationStatus::AuthorizedAlways | CLAuthorizationStatus::AuthorizedWhenInUse => Self::Granted,
            CLAuthorizationStatus::NotDetermined => Self::Undetermined,
            _ => Self::Denied,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Undetermined => "undetermined",
            Self::Granted => "granted",
            Self::Denied => "denied",
        }
    }
}

#[derive(Default)]
struct Seen {
    now: Option<Authorization>,
    reads: u64,
}

#[derive(Default)]
struct Shared {
    seen: Mutex<Seen>,
    changed: Condvar,
    listeners: Mutex<Vec<Listener>>,
    asking: AtomicBool,
}

type Listener = Box<dyn Fn() -> bool + Send>;

impl Shared {
    fn put(&self, now: Authorization) {
        let was = {
            let mut seen = self.seen.locked();
            seen.reads += 1;
            seen.now.replace(now)
        };
        self.changed.notify_all();
        if was.is_some_and(|was| was != now) {
            self.listeners.locked().retain(|listener| listener());
        }
    }

    fn reads(&self) -> u64 {
        self.seen.locked().reads
    }

    fn wait(&self, done: impl Fn(&Seen) -> bool, within: Duration) -> Option<Authorization> {
        let until = Instant::now() + within;
        let mut seen = self.seen.locked();
        while !done(&seen) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            seen = self.changed.wait_timeout(seen, left).map(|(seen, _)| seen).unwrap_or_else(|e| e.into_inner().0);
        }
        seen.now
    }
}

fn shared() -> &'static Arc<Shared> {
    static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();
    SHARED.get_or_init(Default::default)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "AcdeNetworkLocation"]
    #[ivars = Arc<Shared>]
    struct Watcher;

    unsafe impl NSObjectProtocol for Watcher {}

    unsafe impl CLLocationManagerDelegate for Watcher {
        #[unsafe(method(locationManagerDidChangeAuthorization:))]
        fn changed(&self, manager: &CLLocationManager) {
            self.ivars().put(read(manager));
        }
    }
);

impl Watcher {
    fn new(shared: Arc<Shared>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(shared);
        unsafe { msg_send![super(this), init] }
    }
}

thread_local! {
    static MANAGER: RefCell<Option<(Retained<CLLocationManager>, Retained<Watcher>)>> = const { RefCell::new(None) };
}

fn read(manager: &CLLocationManager) -> Authorization {
    unsafe { Authorization::of(manager.authorizationStatus(), CLLocationManager::locationServicesEnabled_class()) }
}

unsafe extern "C-unwind" fn perform(_: *mut c_void) {
    MANAGER.with(|manager| {
        let Some((manager, _)) = &*manager.borrow() else { return };
        let now = read(manager);
        shared().put(now);
        if shared().asking.swap(false, Ordering::SeqCst) && now == Authorization::Undetermined {
            unsafe { manager.requestWhenInUseAuthorization() };
        }
    });
}

struct Asker {
    run_loop: CFRetained<CFRunLoop>,
    source: CFRetained<CFRunLoopSource>,
}

unsafe impl Send for Asker {}
unsafe impl Sync for Asker {}

impl Asker {
    fn poke(&self) {
        self.source.signal();
        self.run_loop.wake_up();
    }

    fn read(&self) -> Option<Authorization> {
        let before = shared().reads();
        self.poke();
        shared().wait(|seen| seen.reads > before, READ)
    }
}

fn run(made: Sender<std::result::Result<Asker, String>>) {
    let manager = unsafe { CLLocationManager::new() };
    let watcher = Watcher::new(shared().clone());
    unsafe { manager.setDelegate(Some(ProtocolObject::from_ref(&*watcher))) };
    let mut context = CFRunLoopSourceContext {
        version: 0,
        info: null_mut(),
        retain: None,
        release: None,
        copyDescription: None,
        equal: None,
        hash: None,
        schedule: None,
        cancel: None,
        perform: Some(perform),
    };
    let (Some(source), Some(run_loop)) = (unsafe { CFRunLoopSource::new(None, 0, &mut context) }, CFRunLoop::current()) else {
        _ = made.send(Err("no run loop for Core Location".into()));
        return;
    };
    run_loop.add_source(Some(&source), unsafe { kCFRunLoopDefaultMode });
    MANAGER.with(|slot| *slot.borrow_mut() = Some((manager, watcher)));
    if made.send(Ok(Asker { run_loop, source })).is_ok() {
        CFRunLoop::run();
    }
}

fn asker() -> Result<&'static Asker> {
    static ASKER: OnceLock<std::result::Result<Asker, String>> = OnceLock::new();
    let asker = ASKER.get_or_init(|| {
        let (made, answer) = mpsc::channel();
        std::thread::Builder::new().name("acde-location".into()).spawn(move || run(made)).map_err(|e| e.to_string())?;
        answer.recv().map_err(|e| e.to_string())?
    });
    asker.as_ref().map_err(|e| failure("network_failed", &format!("Core Location: {e}")))
}

pub(super) fn status() -> Result<Authorization> {
    asker()?.read().ok_or_else(|| failure("network_failed", "Core Location did not report this program's Location access"))
}

pub(super) fn granted() -> Result<()> {
    match status()? {
        Authorization::Granted => Ok(()),
        _ => Err(failure("location_required", "Wi-Fi network names on macOS need Location access for this program (requestLocation())")),
    }
}

fn described() -> bool {
    NSBundle::mainBundle().objectForInfoDictionaryKey(ns_string!("NSLocationWhenInUseUsageDescription")).is_some()
}

pub(super) fn request() -> Result<Authorization> {
    if !described() {
        return Err(failure("unsupported", "this program cannot ask for Location: its Info.plist has no NSLocationWhenInUseUsageDescription"));
    }
    let asker = asker()?;
    let now = status()?;
    if now != Authorization::Undetermined {
        return Ok(now);
    }
    shared().asking.store(true, Ordering::SeqCst);
    let until = Instant::now() + USER_ANSWER;
    loop {
        asker.poke();
        let now = shared().wait(|seen| seen.now.is_some_and(|now| now != Authorization::Undetermined), RECHECK);
        if let Some(now) = now.filter(|now| *now != Authorization::Undetermined) {
            return Ok(now);
        }
        if Instant::now() >= until {
            return Ok(Authorization::Undetermined);
        }
    }
}

pub(super) fn subscribe(listener: impl Fn() -> bool + Send + 'static) {
    shared().listeners.locked().push(Box::new(listener));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn location_authorization_follows_core_location() {
        assert_eq!(Authorization::of(CLAuthorizationStatus::AuthorizedAlways, true), Authorization::Granted);
        assert_eq!(Authorization::of(CLAuthorizationStatus::AuthorizedWhenInUse, true), Authorization::Granted);
        assert_eq!(Authorization::of(CLAuthorizationStatus::NotDetermined, true), Authorization::Undetermined);
        assert_eq!(Authorization::of(CLAuthorizationStatus::Denied, true), Authorization::Denied);
        assert_eq!(Authorization::of(CLAuthorizationStatus::Restricted, true), Authorization::Denied);
    }

    #[test]
    fn this_machine_reports_its_location_access_without_asking() {
        let at = Instant::now();
        let now = status().unwrap_or_else(|e| panic!("{}", e.reason));
        eprintln!("location: {} after {:?}", now.name(), at.elapsed());
        assert!(at.elapsed() < READ, "Core Location answered from its own run loop");
        assert!(!shared().asking.load(Ordering::SeqCst));
    }

    #[test]
    fn location_services_off_reads_as_denied() {
        assert_eq!(Authorization::of(CLAuthorizationStatus::NotDetermined, false), Authorization::Denied);
        assert_eq!(Authorization::of(CLAuthorizationStatus::AuthorizedAlways, false), Authorization::Denied);
    }

    #[test]
    fn a_change_wakes_listeners_but_the_first_answer_does_not() {
        let shared = Shared::default();
        let (tx, rx) = mpsc::channel();
        shared.listeners.locked().push(Box::new(move || tx.send(()).is_ok()));
        shared.put(Authorization::Undetermined);
        assert!(rx.try_recv().is_err());
        shared.put(Authorization::Undetermined);
        assert!(rx.try_recv().is_err());
        shared.put(Authorization::Granted);
        assert!(rx.try_recv().is_ok());
        assert_eq!(shared.wait(|seen| seen.now == Some(Authorization::Granted), Duration::ZERO), Some(Authorization::Granted));
        assert_eq!(shared.reads(), 3);
    }
}
