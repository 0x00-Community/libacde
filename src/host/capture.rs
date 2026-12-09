use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use crate::media::capture::{self, Capture, Device, Kind, Mode, Permission, Tap};

use crate::host::binding::{Args, Buffer, Callback, Error, ErrorKind, Later, Post, Runner, Value};

#[derive(Clone, Copy, Default)]
pub struct Allowed {
    pub camera: bool,
    pub microphone: bool,
}

impl Allowed {
    fn kind(self, kind: Kind) -> bool {
        match kind {
            Kind::Camera => self.camera,
            Kind::Microphone => self.microphone,
        }
    }

    pub(crate) fn any(self) -> bool {
        self.camera || self.microphone
    }
}

#[derive(Default)]
struct State {
    allowed: Allowed,
    opened: Allowed,
    salt: String,
    sources: HashMap<u32, Arc<Capture>>,
    next: u32,
    taps: HashMap<u32, Tap>,
    next_tap: u32,
    on_ended: Option<Callback>,
}

crate::host::realm::realm_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

pub(crate) fn adopt(allowed: Allowed, app: Option<&str>) {
    with_state(|s| {
        s.allowed = allowed;
        s.salt = app.unwrap_or("desktop").to_owned();
    });
}

pub fn clear() {
    let state = with_state(std::mem::take);
    drop(state);
}

pub fn source(id: u32) -> Option<Arc<Capture>> {
    with_state(|s| s.sources.get(&id).cloned())
}

pub(crate) fn register(capture: Arc<Capture>) -> u32 {
    with_state(|s| {
        s.next += 1;
        s.sources.insert(s.next, capture);
        s.next
    })
}

pub(crate) fn unregister(id: u32) {
    let removed = with_state(|s| s.sources.remove(&id));
    drop(removed);
}

pub(crate) fn tap_open(source: u32) -> Option<u32> {
    let capture = self::source(source)?;
    let tap = capture.tap();
    Some(with_state(|s| {
        s.next_tap += 1;
        s.taps.insert(s.next_tap, tap);
        s.next_tap
    }))
}

pub(crate) fn tap_read(id: u32) -> Option<Vec<f32>> {
    with_state(|s| {
        let tap = s.taps.get_mut(&id)?;
        let mut out = vec![0.0; tap.available()];
        let n = tap.take(&mut out);
        out.truncate(n);
        Some(out)
    })
}

pub(crate) fn tap_close(id: u32) {
    with_state(|s| s.taps.remove(&id));
}

fn page_id(salt: &str, id: &str) -> String {
    let mut hash: u64 = 0x9e37_79b9_7f4a_7c15;
    for byte in salt.as_bytes().iter().chain([0u8].iter()).chain(id.as_bytes()) {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3).rotate_left(5);
    }
    format!("{hash:016x}{:016x}", hash.wrapping_mul(0x2545_f491_4f6c_dd1d))
}

fn kind_of(name: &str) -> Option<Kind> {
    match name {
        "audioinput" | "microphone" => Some(Kind::Microphone),
        "videoinput" | "camera" => Some(Kind::Camera),
        _ => None,
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Microphone => "audioinput",
        Kind::Camera => "videoinput",
    }
}

fn permission_name(allowed: bool, kind: Kind) -> &'static str {
    match (allowed, capture::permission(kind)) {
        (false, _) => "denied",
        (true, Permission::Granted) => "granted",
        (true, Permission::Denied) => "denied",
        (true, Permission::Prompt) => "prompt",
    }
}

struct Listed {
    device: Device,
    ids: bool,
    labels: bool,
}

fn list(allowed: Allowed, opened: Allowed, full: bool) -> Vec<Listed> {
    listed(capture::devices(), allowed, full, |kind| opened.kind(kind) || capture::permission(kind) == Permission::Granted)
}

fn listed(devices: Vec<Device>, allowed: Allowed, full: bool, exposed: impl Fn(Kind) -> bool) -> Vec<Listed> {
    let mut listed = Vec::new();
    for kind in [Kind::Microphone, Kind::Camera] {
        if !allowed.kind(kind) {
            continue;
        }
        let labels = exposed(kind);
        let mut found = devices.iter().filter(|d| d.kind == kind).cloned();
        if labels || full {
            listed.extend(found.map(|device| Listed { device, ids: true, labels }));
        } else if let Some(device) = found.next() {
            listed.push(Listed { device, ids: false, labels: false });
        }
    }
    listed
}

fn describe(salt: &str, device: &Device, ids: bool, labels: bool) -> Vec<(&'static str, Value)> {
    let shown = |shown: bool, value: String| if shown { Value::from(value) } else { Value::from("") };
    let modes = device.modes.iter().map(|mode| Value::Array(vec![mode.width.into(), mode.height.into(), mode.frame_rate.into()])).collect();
    vec![
        ("deviceId", shown(ids, page_id(salt, &device.id))),
        ("kind", kind_name(device.kind).into()),
        ("label", shown(labels, device.label.clone())),
        ("groupId", shown(ids, page_id(salt, &device.group))),
        ("facingMode", device.facing.filter(|_| ids).map_or(Value::Null, Value::from)),
        ("modes", Value::Array(modes)),
        ("channelCount", device.channels.into()),
    ]
}

struct Opened {
    salt: String,
    capture: Capture,
}

fn open(kind: Kind, wanted: &str, mode: Option<Mode>, allowed: bool, salt: String) -> Result<Opened, Error> {
    let failed = |message: String| Error::new(ErrorKind::Error, message);
    if !allowed {
        return Err(failed("NotAllowedError: this app's manifest does not ask for this device".into()));
    }
    capture::authorize(kind).map_err(|e| failed(e.to_string()))?;
    let candidates: Vec<Device> = capture::devices().into_iter().filter(|d| d.kind == kind).collect();
    let device = if wanted.is_empty() { candidates.first() } else { candidates.iter().find(|d| page_id(&salt, &d.id) == wanted) };
    let device = device.ok_or_else(|| failed("NotFoundError: the requested device is not there".into()))?;
    let capture = Capture::open(device, mode, Some(&salt)).map_err(|e| failed(e.to_string()))?;
    if kind == Kind::Camera {
        if capture.first_frame(Duration::from_secs(5)).is_none() {
            return Err(failed(format!("NotReadableError: {} gives no picture", device.label)));
        }
        _ = crate::gpu::Gpu::shared();
    }
    Ok(Opened { salt, capture })
}

fn opened(Opened { salt, capture }: Opened, post: Post) -> Value {
    let capture = Arc::new(capture);
    let id = with_state(|s| {
        match capture.device().kind {
            Kind::Camera => s.opened.camera = true,
            Kind::Microphone => s.opened.microphone = true,
        }
        s.next += 1;
        s.sources.insert(s.next, capture.clone());
        s.next
    });
    capture.on_end(move |reason| _ = post.post(move || ended(id, reason)));
    let frame = capture.frame().map(|(_, f)| (f.width, f.height));
    let (width, height) = frame.or(capture.mode().map(|m| (m.width, m.height))).unwrap_or((0, 0));
    let frame_rate = capture.mode().map_or(0.0, |m| m.frame_rate);
    let mut summary = describe(&salt, capture.device(), true, true);
    summary.extend([("source", id.into()), ("width", width.into()), ("height", height.into()), ("frameRate", frame_rate.into())]);
    Value::Object(summary)
}

fn ended(id: u32, reason: String) {
    let Some(callback) = with_state(|s| s.sources.contains_key(&id).then(|| s.on_ended.clone()).flatten()) else { return };
    callback.call(vec![id.into(), reason.into()]);
}

fn positive(args: &mut dyn Args, i: usize) -> Option<f64> {
    Some(args.f64(i)).filter(|n| n.is_finite() && *n > 0.0)
}

fn kind_arg(args: &mut dyn Args, what: &str) -> Result<Kind, Error> {
    kind_of(&args.string(0)).ok_or_else(|| Error::new(ErrorKind::Type, format!("capture.{what}: unknown kind")))
}

crate::host::binding::natives! { pub(crate) CAPTURE:
    "devices" => fn devices(args) {
        let full = args.bool(0);
        let (allowed, opened, salt) = with_state(|s| (s.allowed, s.opened, s.salt.clone()));
        let described = move |listed: Vec<Listed>| {
            let devices = listed.iter().map(|Listed { device, ids, labels }| Value::Object(describe(&salt, device, *ids, *labels)));
            Ok(Value::Array(devices.collect()))
        };
        Ok(Value::Later(Later::then(Runner::Thread("acde-capture"), move || Ok(list(allowed, opened, full)), described)))
    }
    "permission" => fn permission(args) {
        let kind = kind_arg(args, "permission")?;
        let allowed = with_state(|s| s.allowed.kind(kind));
        Ok(permission_name(allowed, kind).into())
    }
    "open" => fn open_native(args) {
        let kind = kind_arg(args, "open")?;
        let wanted = args.string(1);
        let (width, height, frame_rate) = (positive(args, 2), positive(args, 3), positive(args, 4));
        let mode = match (width, height) {
            (Some(width), Some(height)) => Some(Mode { width: width as u32, height: height as u32, frame_rate: frame_rate.unwrap_or(30.0) }),
            _ => None,
        };
        let (allowed, salt) = with_state(|s| (s.allowed.kind(kind), s.salt.clone()));
        let post = args.post();
        let work = move || open(kind, &wanted, mode, allowed, salt);
        Ok(Value::Later(Later::then(Runner::Thread("acde-capture"), work, move |made| Ok(opened(made, post)))))
    }
    "frame" => fn frame(args) {
        let (id, seen) = (args.u32(0), args.f64(1));
        let Some((seq, frame)) = source(id).and_then(|capture| capture.frame()) else { return Ok(Value::Null) };
        if seq as f64 <= seen {
            return Ok(Value::Null);
        }
        Ok(Value::Object(vec![
            ("seq", (seq as f64).into()),
            ("width", frame.width.into()),
            ("height", frame.height.into()),
            ("data", Value::Buffer(Buffer::bytes(frame.rgba.clone()))),
        ]))
    }
    "close" => fn close(args) {
        let id = args.u32(0);
        with_state(|s| s.sources.remove(&id));
        Ok(Value::Undefined)
    }
    "onEnded" => fn on_ended(args) {
        let Some(callback) = args.callback(0) else { return Err(Error::new(ErrorKind::Type, "capture.onEnded: not a function")) };
        with_state(|s| s.on_ended = Some(callback));
        Ok(Value::Undefined)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera(id: &str, label: &str) -> Device {
        Device { id: id.into(), kind: Kind::Camera, label: label.into(), group: id.into(), facing: Some("user"), modes: Vec::new(), channels: 0 }
    }

    fn labels(listed: &[Listed]) -> Vec<String> {
        listed
            .iter()
            .map(|Listed { device, ids, labels }| match describe("app", device, *ids, *labels).into_iter().find(|(name, _)| *name == "label") {
                Some((_, Value::String(label))) => label,
                _ => String::new(),
            })
            .collect()
    }

    #[test]
    fn a_page_asking_for_the_full_list_sees_no_labels_before_it_may_use_the_device() {
        let devices = vec![camera("front", "FaceTime HD Camera"), camera("desk", "Desk Camera")];
        let allowed = Allowed { camera: true, microphone: false };
        let full = listed(devices.clone(), allowed, true, |_| false);
        assert_eq!(full.len(), 2, "the page can still choose among the cameras");
        assert_eq!(labels(&full), ["", ""]);
        let plain = listed(devices.clone(), allowed, false, |_| false);
        assert_eq!((plain.len(), plain[0].ids), (1, false), "before permission one device per kind, with no id");
        let granted = listed(devices.clone(), allowed, false, |kind| kind == Kind::Camera);
        assert_eq!(labels(&granted), ["FaceTime HD Camera", "Desk Camera"]);
        assert!(listed(devices, Allowed::default(), true, |_| true).is_empty(), "no grant, no devices");
    }
}
