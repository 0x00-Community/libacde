use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::host::binding::{Args, Callback, Error, ErrorKind, Input, Later, Settle, Value};
use crate::host::surface::{DragImage, Event, PanelOpening, Surface};
use crate::render::{ClipboardEntry, WindowFrame};

use super::{STATE, traced};
use crate::host::activation;

const CLIPBOARD_WAIT: Duration = Duration::from_secs(2);

const MOTION_SAMPLES: usize = 24;

#[derive(Default)]
pub(super) struct Wake {
    waiting: Option<Settle>,
    then: Option<Callback>,
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn wake_up(wake: &Mutex<Wake>) {
    let (waiting, then) = {
        let mut wake = lock(wake);
        (wake.waiting.take(), wake.then.take())
    };
    if let Some(waiting) = waiting {
        waiting.ok(Value::Undefined);
    }
    if let Some(then) = then {
        then.call(Vec::new());
    }
}

fn surface<R>(f: impl FnOnce(&Surface) -> R) -> Result<R, Error> {
    STATE.with(|s| s.borrow().surface.as_ref().map(f)).ok_or_else(|| Error::new(ErrorKind::Error, "surface: released"))
}

pub(crate) fn clipboard_files(reply: crate::host::platform::ClipboardFilesReply) -> Result<(), Error> {
    surface(|surface| surface.clipboard_files(reply))
}

fn file_paths(uris: &str) -> Vec<String> {
    let path = |line: &str| url::Url::parse(line).ok().filter(|url| url.scheme() == "file")?.to_file_path().ok()?.to_str().map(str::to_owned);
    uris.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')).filter_map(path).collect()
}

fn outgoing(uris: Option<&str>, given: &Input) -> Vec<crate::runtime::Outgoing> {
    let mut files: Vec<_> = uris.map(file_paths).unwrap_or_default().iter().filter_map(|path| crate::host::capabilities::fs::export(path)).collect();
    for item in given.items() {
        if let Some(key) = item.get("key").and_then(Input::as_str) {
            files.extend(crate::host::picker::export(key));
        } else if let Some(data) = item.get("data").and_then(Input::bytes) {
            let name = item.get("name").and_then(Input::as_str).unwrap_or_default();
            files.push(crate::runtime::Outgoing::bytes(name, data.to_vec()));
        }
    }
    files
}

pub(super) fn type_error(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::Type, message)
}

fn token(a: &mut dyn Args, i: usize, name: &str) -> Result<u64, Error> {
    a.string(i).parse().map_err(|_| type_error(format!("{name}: not a token")))
}

fn claimed(token: u64) -> Result<(), Error> {
    if activation::realm() == activation::Realm::Frame {
        return Ok(());
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        match s.claim == Some(token) {
            true => {
                s.claim = None;
                Ok(())
            }
            false => Err(Error::failure("claimSurface: not the window this page was given", None, "NotAllowedError")),
        }
    })
}

fn desktop_only(what: &str) -> Result<(), Error> {
    match activation::realm() {
        activation::Realm::Desktop => Ok(()),
        _ => Err(Error::failure(format!("{what}: panels belong to the desktop"), None, "NotAllowedError")),
    }
}

fn number(input: Option<&Input>) -> Option<f64> {
    match input {
        Some(Input::Number(n)) if n.is_finite() => Some(*n),
        _ => None,
    }
}

fn round_rect(a: &mut dyn Args, from: usize) -> [i32; 4] {
    [0, 1, 2, 3].map(|i| a.f64(from + i).round() as i32)
}

fn grab(a: &mut dyn Args) -> Result<u32, Error> {
    match a.string(0).as_str() {
        "pointer" => Ok(1),
        "keyboard" => Ok(2),
        other => Err(type_error(format!("grab: no kind {other}"))),
    }
}

pub(crate) fn event_value(event: Event) -> Vec<(&'static str, Value)> {
    let mut fields: Vec<(&'static str, Value)> = vec![("type", (*event.kind).to_owned().into())];
    let numbers = [
        ("window", event.window.map(f64::from)),
        ("x", event.x),
        ("y", event.y),
        ("button", event.button.map(f64::from)),
        ("deltaX", event.delta_x),
        ("deltaY", event.delta_y),
        ("code", event.code.map(f64::from)),
        ("width", event.width),
        ("height", event.height),
        ("time", event.time),
        ("scale", event.scale),
        ("parent", event.parent.map(f64::from)),
    ];
    fields.extend(numbers.into_iter().filter_map(|(name, value)| Some((name, value?.into()))));
    let strings = [("key", event.key), ("title", event.title), ("appId", event.app_id), ("state", event.state), ("previous", event.previous)];
    fields.extend(strings.into_iter().filter_map(|(name, value)| Some((name, value?.into()))));
    if let Some(mime) = event.mime {
        fields.push(("mime", mime.into_iter().collect::<Vec<String>>().into()));
    }
    if let Some(data) = event.data {
        let data: serde_json::Map<String, serde_json::Value> = data.into_iter().map(|(kind, text)| (kind.to_string(), text.to_string().into())).collect();
        fields.push(("data", Value::Json(data.into())));
    }
    if let Some(files) = event.files {
        fields.push(("files", files.into_iter().collect::<Vec<String>>().into()));
    }
    if let Some(pen) = event.pen {
        let pen = vec![
            ("pressure", pen.pressure.into()),
            ("tangentialPressure", pen.tangential_pressure.into()),
            ("tiltX", pen.tilt_x.into()),
            ("tiltY", pen.tilt_y.into()),
            ("twist", pen.twist.into()),
            ("eraser", pen.eraser.into()),
        ];
        fields.push(("pen", Value::Object(pen)));
    }
    fields
}

fn clipboard(input: &Input) -> Vec<ClipboardEntry> {
    let entry = |item: &Input| {
        let mime = item.get("type")?.as_str()?.to_owned();
        let data = match item.get("data")? {
            Input::String(text) => text.clone().into_bytes(),
            Input::Bytes(bytes) => bytes.clone(),
            _ => return None,
        };
        Some(ClipboardEntry::new(mime, data))
    };
    input.items().iter().filter_map(entry).collect()
}

fn answer_within<T: Send + 'static>(settle: Settle, wait: Duration, fallback: T, make: fn(T) -> Value) -> impl FnOnce(T) + Send + 'static {
    let settle = Arc::new(Mutex::new(Some(settle)));
    let late = settle.clone();
    let timer = std::thread::Builder::new().name("acde-clipboard-wait".into()).spawn(move || {
        std::thread::sleep(wait);
        if let Some(settle) = lock(&late).take() {
            settle.ok(make(fallback));
        }
    });
    if let Err(e) = timer {
        log::warn!("clipboard: no thread for the time limit: {e}");
    }
    move |answer| {
        if let Some(settle) = lock(&settle).take() {
            settle.ok(make(answer));
        }
    }
}

fn drag_icon(input: &Input) -> Option<DragImage> {
    let (width, height) = (number(input.get("width"))? as u32, number(input.get("height"))? as u32);
    let (side, area) = crate::render::canvas_limits();
    if width == 0 || height == 0 || width > side || height > side || u64::from(width) * u64::from(height) > area {
        return None;
    }
    let hotspot = (number(input.get("hotX")).unwrap_or(0.0) as i32, number(input.get("hotY")).unwrap_or(0.0) as i32);
    let scene = match number(input.get("picture")).and_then(|id| crate::host::dom::take_picture(id as u32)) {
        Some(scene) => scene,
        None => {
            let rgba = input.get("rgba")?.bytes().filter(|b| crate::host::binding::rgba_len(width, height) == Some(b.len()))?;
            crate::render::Capture::bitmap(width, height, rgba.to_vec())
        }
    };
    Some(DragImage { width, height, scene, hotspot })
}

fn frame_theme(a: &mut dyn Args) -> crate::render::FrameTheme {
    use crate::render::{ButtonSide, FrameColors, FrameStyle, FrameTheme, TitleAlign};
    let mut color = |i: usize| {
        let v = a.f64(i);
        (0.0..=f64::from(u32::MAX)).contains(&v).then(|| (v as u32).to_be_bytes())
    };
    let mut colors = [FrameColors::default(); 4];
    for (i, c) in colors.iter_mut().enumerate() {
        let at = i * 4;
        *c = FrameColors { background: color(at), title: color(at + 1), line: color(at + 2), buttons: color(at + 3) };
    }
    let pick = |a: &mut dyn Args, i: usize| a.f64(i) as u32 as usize;
    FrameTheme {
        active: colors[0],
        inactive: colors[1],
        light: [colors[2], colors[3]],
        style: [None, Some(FrameStyle::Mac), Some(FrameStyle::Windows)].get(pick(a, 16)).copied().flatten(),
        side: [None, Some(ButtonSide::Left), Some(ButtonSide::Right)].get(pick(a, 17)).copied().flatten(),
        align: [None, Some(TitleAlign::Center), Some(TitleAlign::Start)].get(pick(a, 18)).copied().flatten(),
    }
}

fn window_frame(a: &mut dyn Args) -> Result<(WindowFrame, crate::render::WindowControls), Error> {
    use crate::render::{ControlsShown, WindowControls};
    let height = a.f64(1);
    let height = (height.is_finite() && height >= 1.0).then(|| height.round().min(f64::from(u16::MAX)) as u32);
    let frame = match (a.f64(0) as i64, height) {
        (0, _) => WindowFrame::None,
        (1, Some(height)) => WindowFrame::Bar { height },
        (2, Some(height)) => WindowFrame::Overlay { height },
        _ => return Err(type_error("setFrame: the frame is 0 (none), 1 (title bar) or 2 (overlay), with a height of at least 1")),
    };
    let mut color = |i: usize| {
        let v = a.f64(i);
        (0.0..=f64::from(u32::MAX)).contains(&v).then(|| (v as u32).to_be_bytes())
    };
    let (background, symbol) = (color(3), color(4));
    let (x, y) = (a.f64(5), a.f64(6));
    let controls = WindowControls {
        shown: [ControlsShown::Always, ControlsShown::Hover, ControlsShown::Never].get(a.f64(2) as usize).copied().unwrap_or_default(),
        background,
        symbol,
        first: (x.is_finite() && y.is_finite()).then_some([x, y]),
        area: a.bool(7),
    };
    Ok((frame, controls))
}

crate::host::binding::natives! { pub(crate) SURFACE:
    "claim" => fn surface_claim(a) {
        let token = token(a, 0, "claimSurface")?;
        claimed(token)?;
        let render = crate::host::dom::render_handle().ok_or_else(|| Error::new(ErrorKind::Error, "claimSurface: this web has no document yet"))?;
        let options = a.input(1);
        let height = number(options.get("frame")).filter(|height| *height >= 1.0).map(|height| height.round().min(f64::from(u16::MAX)) as u32);
        let overlay = options.get("overlay").is_some_and(Input::is_true);
        let frame = match height {
            None => WindowFrame::None,
            Some(height) if overlay => WindowFrame::Overlay { height },
            Some(height) => WindowFrame::Bar { height },
        };
        let (app, platform) = STATE.with(|s| (s.borrow().app.clone(), s.borrow().platform.clone()));
        let platform = platform.ok_or_else(|| Error::new(ErrorKind::Error, "claimSurface: this web has no platform"))?;
        let surface = Surface::claim(&platform, token, render, frame, app).map_err(|e| Error::new(ErrorKind::Error, e))?;
        if let Some((width, height, scale)) = surface.size() {
            crate::host::dom::with_dom(|dom| dom.resize(width, height, scale as f32));
        }
        let (armed, wake) = STATE.with(|s| (s.borrow().armed.clone(), s.borrow().wake.clone()));
        surface.set_waker(Some(Arc::new(move || {
            if armed.swap(false, Ordering::SeqCst) {
                wake_up(&wake);
            }
        })));
        let (x, y) = surface.content_offset();
        let shape = Value::Object(vec![
            ("window", surface.window().into()),
            ("hosted", surface.hosted().into()),
            ("hostControls", surface.host_controls().into()),
            ("minimizable", surface.minimizable().into()),
            ("pointerLock", surface.pointer_lock().into()),
            ("textInput", surface.text_input().into()),
            ("contentOffset", Value::Array(vec![x.into(), y.into()])),
        ]);
        STATE.with(|s| s.borrow_mut().surface = Some(surface));
        Ok(shape)
    }
    "pump" => fn surface_pump(a) {
        let (events, routed) = crate::host::iframe::route(surface(Surface::pump)?);
        activation::note(&events);
        activation::relayed(&routed);
        for event in events.iter().filter(|event| event.kind == "dnddrop") {
            let files = event.files.as_deref().filter(|_| event.external == Some(true));
            crate::host::picker::note_drop(files.unwrap_or_default());
        }
        traced(&events);
        crate::host::iframe::pumped(&events);
        let list = events
            .into_iter()
            .map(|event| {
                let stamp = event.stamp;
                let mut fields = event_value(event);
                fields.extend(stamp.map(|stamp| ("stamp", stamp.into())));
                Value::Object(fields)
            })
            .collect();
        Ok(Value::Array(list))
    }
    "wait" => fn surface_wait(a) {
        let (later, settle) = Later::deferred();
        let ready = STATE.with(|s| {
            let s = s.borrow();
            s.armed.store(true, Ordering::SeqCst);
            let ready = s.surface.as_ref().is_none_or(Surface::has_events);
            if ready {
                s.armed.store(false, Ordering::SeqCst);
                return Some(settle);
            }
            let replaced = lock(&s.wake).waiting.replace(settle);
            if let Some(replaced) = replaced {
                replaced.ok(Value::Undefined);
            }
            None
        });
        if let Some(settle) = ready {
            settle.ok(Value::Undefined);
        }
        Ok(Value::Later(later))
    }
    "waitThen" => fn surface_wait_then(a) {
        let callback = a.callback(0).ok_or_else(|| type_error("waitThen: a function"))?;
        let ready = STATE.with(|s| {
            let s = s.borrow();
            lock(&s.wake).then = Some(callback);
            s.armed.store(true, Ordering::SeqCst);
            let ready = s.surface.as_ref().is_none_or(Surface::has_events);
            (ready && s.armed.swap(false, Ordering::SeqCst)).then(|| s.wake.clone())
        });
        if let Some(wake) = ready {
            wake_up(&wake);
        }
        Ok(Value::Undefined)
    }
    "requestFrame" => fn surface_request_frame(a) {
        surface(Surface::request_frame)?;
        Ok(Value::Undefined)
    }
    "requestMode" => fn surface_request_mode(a) {
        let mode = match a.string(0).as_str() {
            "free" => 1,
            "fixed" => 2,
            "pinned" => 3,
            "fullscreen" => return Err(type_error("requestMode: full screen is a window state, use requestState('fullscreen')")),
            other => return Err(type_error(format!("requestMode: no mode {other}"))),
        };
        surface(|surface| surface.request_mode(mode))?;
        Ok(Value::Undefined)
    }
    "requestState" => fn surface_request_state(a) {
        let state = a.string(0).parse::<crate::model::WindowState>().map_err(|e| type_error(format!("requestState: {e}")))?;
        if state == crate::model::WindowState::Fullscreen {
            activation::consume("requestState(fullscreen)")?;
        }
        surface(|surface| surface.request_state(state as u32))?;
        Ok(Value::Undefined)
    }
    "setGrabHint" => fn surface_set_grab_hint(a) {
        let (rect, edges) = (round_rect(a, 0), a.f64(4) as u32);
        surface(|surface| surface.set_grab_hint(rect, edges))?;
        Ok(Value::Undefined)
    }
    "setBackdrop" => fn surface_set_backdrop(a) {
        let rect = round_rect(a, 0);
        let [radius, blur, saturate, brightness, k] = [4, 5, 6, 7, 8].map(|i| a.f64(i));
        let k = if k.is_finite() { k } else { acde_scene::corner::ROUND };
        let effect = [radius, blur, saturate, brightness, acde_scene::corner::exponent(k)];
        surface(|surface| surface.set_backdrop(rect, effect))?;
        Ok(Value::Undefined)
    }
    "setBounds" => fn surface_set_bounds(a) {
        let bounds = [0, 1, 2, 3].map(|i| a.f64(i));
        if bounds[2..].iter().any(|n| n.is_finite() && *n < 1.0) {
            return Err(type_error("setBounds: a width and a height are at least 1"));
        }
        surface(|surface| surface.set_bounds(bounds))?;
        Ok(Value::Undefined)
    }
    "setSizeLimits" => fn surface_set_size_limits(a) {
        let limits = [0, 1, 2, 3].map(|i| a.f64(i)).map(|n| if n.is_finite() && n > 0.0 { n } else { 0.0 });
        surface(|surface| surface.set_size_limits(limits))?;
        Ok(Value::Undefined)
    }
    "center" => fn surface_center(a) {
        surface(Surface::center)?;
        Ok(Value::Undefined)
    }
    "setFrame" => fn surface_set_frame(a) {
        let (frame, controls) = window_frame(a)?;
        let offset = surface(|surface| {
            surface.set_frame(frame, controls);
            surface.content_offset()
        })?;
        Ok(Value::Array(vec![offset.0.into(), offset.1.into()]))
    }
    "setVisible" => fn surface_set_visible(a) {
        let visible = a.bool(0);
        surface(|surface| surface.set_visible(visible))?;
        Ok(Value::Undefined)
    }
    "requestActivate" => fn surface_request_activate(a) {
        activation::require("requestActivate")?;
        surface(Surface::request_activate)?;
        Ok(Value::Undefined)
    }
    "requestGrab" => fn surface_request_grab(a) {
        let kind = grab(a)?;
        activation::require("requestGrab")?;
        surface(|surface| surface.request_grab(kind, true))?;
        Ok(Value::Undefined)
    }
    "releaseGrab" => fn surface_release_grab(a) {
        let kind = grab(a)?;
        surface(|surface| surface.request_grab(kind, false))?;
        Ok(Value::Undefined)
    }
    "lockPointer" => fn surface_lock_pointer(a) {
        let on = a.bool(0);
        match on {
            true => activation::lock_pointer("lockPointer")?,
            false => activation::unlock_pointer(),
        }
        surface(|surface| surface.lock_pointer(on))?;
        Ok(Value::Undefined)
    }
    "openPanel" => fn surface_open_panel(a) {
        desktop_only("openPanel")?;
        let id = a.f64(0) as u32;
        let token = token(a, 1, "openPanel")?;
        let rect = round_rect(a, 2);
        let [exclusive, user_only, popup] = [6, 7, 8].map(|i| a.input(i).is_true());
        let parent = Some(a.f64(9)).filter(|p| p.is_finite() && *p > 0.0).map(|p| p as u32);
        let kind = Some(a.f64(10)).filter(|k| k.is_finite() && *k >= 0.0).map_or(PanelOpening::FLOATING, |k| k as u32);
        let opening = PanelOpening { id, token, rect, exclusive, user_only, popup, parent, kind };
        Ok(surface(|surface| surface.open_panel(opening))?.into())
    }
    "placePanel" => fn surface_place_panel(a) {
        desktop_only("placePanel")?;
        let (id, rect, input) = (a.f64(0) as u32, round_rect(a, 1), round_rect(a, 5));
        surface(|surface| surface.place_panel(id, rect, input))?;
        Ok(Value::Undefined)
    }
    "closePanel" => fn surface_close_panel(a) {
        desktop_only("closePanel")?;
        let id = a.f64(0) as u32;
        surface(|surface| surface.close_panel(id))?;
        Ok(Value::Undefined)
    }
    "reservePanel" => fn surface_reserve_panel(a) {
        desktop_only("reservePanel")?;
        let (id, edge, thickness) = (a.f64(0) as u32, a.f64(1) as u32, a.f64(2).max(0.0));
        surface(|surface| surface.reserve_panel(id, edge, thickness))?;
        Ok(Value::Undefined)
    }
    "setDoubleClick" => fn surface_set_double_click(a) {
        let action = a.string(0).parse::<crate::model::DoubleClick>().map_err(|e| type_error(format!("setDoubleClick: {e}")))?;
        surface(|surface| surface.set_double_click(action as u32))?;
        Ok(Value::Undefined)
    }
    "setFrameTheme" => fn surface_set_frame_theme(a) {
        let theme = frame_theme(a);
        surface(|surface| surface.set_frame_theme(theme))?;
        Ok(Value::Undefined)
    }
    "setWindowLook" => fn surface_set_window_look(a) {
        let count = (0..).take_while(|&i| !a.is_undefined(i)).count();
        let numbers: Vec<f64> = (0..count).map(|i| a.f64(i)).collect();
        let look = match numbers.is_empty() {
            true => None,
            false => Some(crate::render::WindowLook::from_numbers(&numbers).ok_or_else(|| type_error("setWindowLook: the numbers do not make a window look"))?),
        };
        surface(|surface| surface.set_window_look(look))?;
        Ok(Value::Undefined)
    }
    "setMaterial" => fn surface_set_material(a) {
        let name = a.string(0);
        let options = a.json(1).unwrap_or(serde_json::Value::Null);
        let material = crate::render::WindowMaterial::from_options(&name, &options).map_err(type_error)?;
        let effective = material.name.clone();
        surface(|surface| surface.set_material(material))?;
        Ok(effective.into())
    }
    "motion" => fn surface_motion(a) {
        let name = if a.is_undefined(0) { "standard".to_owned() } else { a.string(0) };
        let Some(preset) = acde_scene::motion::Preset::parse(&name) else { return Ok(Value::Null) };
        let curve = preset.curve();
        Ok(Value::Object(vec![
            ("preset", name.into()),
            ("wire", f64::from(preset.to_wire()).into()),
            ("duration", (curve.length() * 1000.0).into()),
            ("easing", curve.css(MOTION_SAMPLES).into()),
        ]))
    }
    "setPageDark" => fn surface_set_page_dark(a) {
        let dark = a.bool(0);
        surface(|surface| surface.set_page_dark(dark))?;
        Ok(Value::Undefined)
    }
    "setClipboard" => fn surface_set_clipboard(a) {
        activation::require("setClipboard")?;
        let entries = clipboard(&a.input(0));
        let uris = ClipboardEntry::find(&entries, ClipboardEntry::URI_LIST).map(|entry| String::from_utf8_lossy(&entry.data).into_owned());
        let files = outgoing(uris.as_deref(), &a.input(1));
        surface(|surface| surface.set_clipboard(entries, files))?;
        Ok(Value::Undefined)
    }
    "clipboardTypes" => fn surface_clipboard_types(a) {
        activation::paste("clipboardTypes", activation::Flavour::Types)?;
        let (later, settle) = Later::deferred();
        let reply = answer_within(settle, CLIPBOARD_WAIT, Vec::new(), |types: Vec<String>| types.into());
        surface(|surface| surface.clipboard_types(Box::new(reply)))?;
        Ok(Value::Later(later))
    }
    "readClipboard" => fn surface_read_clipboard(a) {
        let mime = a.string(0);
        activation::paste("readClipboard", activation::Flavour::Mime(&mime))?;
        let (later, settle) = Later::deferred();
        let reply = answer_within(settle, CLIPBOARD_WAIT, None, |data: Option<Vec<u8>>| data.map_or(Value::Null, Value::from));
        surface(|surface| surface.read_clipboard(mime, Box::new(reply)))?;
        Ok(Value::Later(later))
    }
    "startDrag" => fn surface_start_drag(a) {
        activation::drag("startDrag")?;
        let data: HashMap<String, String> = match a.input(0) {
            Input::Object(fields) => fields.into_iter().filter_map(|(name, value)| match value {
                Input::String(text) => Some((name, text)),
                _ => None,
            }).collect(),
            _ => HashMap::new(),
        };
        let icon = drag_icon(&a.input(1));
        let files = outgoing(data.get(ClipboardEntry::URI_LIST).map(String::as_str), &a.input(2));
        surface(|surface| surface.start_drag(data, icon, files))?;
        Ok(Value::Undefined)
    }
    "setTitle" => fn surface_set_title(a) {
        let title = a.string(0);
        surface(|surface| surface.set_title(&title))?;
        Ok(Value::Undefined)
    }
    "setImeArea" => fn surface_set_ime_area(a) {
        let rect = [0, 1, 2, 3].map(|i| a.f64(i));
        surface(|surface| surface.set_ime_area(rect))?;
        Ok(Value::Undefined)
    }
    "setTextInput" => fn surface_set_text_input(a) {
        let state = a.given(0).then(|| {
            let text = a.utf16(0);
            let rect = round_rect(a, 5);
            crate::render::TextInput::new(&text, a.f64(1) as usize, a.f64(2) as usize, [a.f64(3) as u32, a.f64(4) as u32], rect)
        });
        surface(|surface| surface.set_text_input(state))?;
        Ok(Value::Undefined)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use crate::host::activation::{Realm, User};
    use crate::host::platform::Window;
    use crate::host::surface::Surface;
    use crate::model::{Event, Waker};
    use crate::render::SurfaceCommand;

    #[derive(Default)]
    struct Heard {
        events: Mutex<Vec<Event>>,
        commands: Mutex<Vec<&'static str>>,
        icons: Mutex<Vec<Option<(u32, u32)>>>,
        dragged: Mutex<Vec<std::collections::HashMap<String, String>>>,
    }

    impl Heard {
        fn dragged(&self) -> Option<std::collections::HashMap<String, String>> {
            self.dragged.lock().unwrap().pop()
        }

        fn commands(&self) -> Vec<&'static str> {
            self.commands.lock().unwrap().clone()
        }

        fn icons(&self) -> Vec<Option<(u32, u32)>> {
            self.icons.lock().unwrap().clone()
        }

        fn input(&self, kind: &str, key: Option<&str>) {
            self.push(Event { kind: kind.to_owned().into(), key: key.map(str::to_owned), ..Default::default() });
        }

        fn push(&self, event: Event) {
            self.events.lock().unwrap().push(event);
        }

        fn key(&self, kind: &str, code: u32, key: &str) {
            self.push(Event { kind: kind.to_owned().into(), code: Some(code), key: Some(key.to_owned()), ..Default::default() });
        }

        fn paste(&self) {
            let (modifier, name) = if cfg!(target_os = "macos") { (125, "Meta") } else { (29, "Control") };
            self.key("keydown", modifier, name);
            self.key("keydown", 47, "v");
            self.key("keyup", 47, "v");
        }
    }

    struct Recording(Arc<Heard>);

    impl Window for Recording {
        fn window(&self) -> u32 {
            1
        }

        fn content_offset(&self) -> (f64, f64) {
            (0.0, 0.0)
        }

        fn pump(&self) -> Vec<Event> {
            std::mem::take(&mut *self.0.events.lock().unwrap())
        }

        fn has_events(&self) -> bool {
            !self.0.events.lock().unwrap().is_empty()
        }

        fn set_waker(&self, _: Option<Waker>) {}

        fn send(&self, command: SurfaceCommand) {
            let name = match command {
                SurfaceCommand::ReadClipboard { reply, .. } => {
                    reply(Some(b"secret".to_vec()));
                    "readClipboard"
                }
                SurfaceCommand::ClipboardTypes(reply) => {
                    reply(vec!["text/plain".to_owned()]);
                    "clipboardTypes"
                }
                SurfaceCommand::SetClipboard(_) => "setClipboard",
                SurfaceCommand::StartDrag(data, icon) => {
                    self.0.dragged.lock().unwrap().push(data);
                    self.0.icons.lock().unwrap().push(icon.map(|icon| (icon.width, icon.height)));
                    "startDrag"
                }
                SurfaceCommand::State(_) => "requestState",
                SurfaceCommand::Activate => "requestActivate",
                SurfaceCommand::Grab(_, true) => "requestGrab",
                SurfaceCommand::Grab(_, false) => "releaseGrab",
                SurfaceCommand::PointerLock(true) => "lockPointer",
                SurfaceCommand::PointerLock(false) => "unlockPointer",
                _ => "other",
            };
            self.0.commands.lock().unwrap().push(name);
        }
    }

    fn with_window<R>(realm: Realm, run: impl FnOnce(&Heard, &dyn Fn(&str) -> String, &Arc<User>) -> R) -> R {
        let heard = Arc::new(Heard::default());
        let user = Arc::new(User::new(realm));
        let (window, adopted) = (heard.clone(), user.clone());
        let setup = move || {
            super::super::adopt(None, Arc::new(crate::host::platform::Headless), Some(42), Arc::default());
            crate::host::activation::adopt(adopted);
            super::STATE.with(|s| s.borrow_mut().surface = Some(Surface::of(Box::new(Recording(window)))));
        };
        crate::host::j8web::test_page(&[("surface", super::SURFACE)], setup, |eval| {
            eval(&format!("var attempt = {TRY}"));
            run(&heard, eval, &user)
        })
    }

    const TRY: &str = "(call) => { try { call(); return 'sent' } catch (error) { return error.code ?? error.message } }";

    #[test]
    fn a_page_reads_the_clipboard_only_for_a_paste_gesture_and_each_flavour_once() {
        with_window(Realm::Window, |heard, eval, user| {
            let read = |mime: &str| eval(&format!("attempt(() => surface.readClipboard('{mime}'))"));
            let types = || eval("attempt(() => surface.clipboardTypes())");
            assert_eq!(read("text/plain"), "NotAllowedError");
            assert_eq!(types(), "NotAllowedError");
            heard.key("keydown", 47, "v");
            heard.key("keydown", 30, "a");
            heard.input("pointerdown", None);
            eval("surface.pump()");
            assert_eq!(types(), "NotAllowedError", "plain keys and clicks are no paste");
            assert_eq!(read("text/plain"), "NotAllowedError", "plain keys and clicks are no paste");
            user.grant();
            assert_eq!(read("text/plain"), "NotAllowedError", "a menu click the launcher hands over is no paste");
            assert!(heard.commands().is_empty(), "nothing reached the clipboard: {:?}", heard.commands());
            heard.paste();
            eval("surface.pump()");
            assert_eq!(types(), "sent");
            assert_eq!(types(), "NotAllowedError", "one paste lists the flavours once");
            assert_eq!(read("text/plain"), "sent");
            assert_eq!(read("image/png"), "sent");
            assert_eq!(read("text/plain"), "NotAllowedError", "one paste reads each flavour once");
            heard.key("keydown", 47, "v");
            eval("surface.pump()");
            assert_eq!(read("text/plain"), "sent", "the next paste, modifier still held, reads again");
            heard.input("deactivate", None);
            eval("surface.pump()");
            assert_eq!(read("image/png"), "NotAllowedError", "a window in the background reads nothing");
            heard.input("activate", None);
            heard.key("keydown", 47, "v");
            eval("surface.pump()");
            assert_eq!(read("text/plain"), "NotAllowedError", "the modifiers held before the window left are let go");
            assert_eq!(heard.commands(), ["clipboardTypes", "readClipboard", "readClipboard", "readClipboard"]);
        });
    }

    #[test]
    fn a_page_writes_the_clipboard_after_a_key_press_or_a_menu_click() {
        with_window(Realm::Window, |heard, eval, user| {
            let write = "attempt(() => surface.setClipboard([{ type: 'text/plain', data: 'x' }]))";
            assert_eq!(eval(write), "NotAllowedError");
            heard.input("keydown", Some("c"));
            eval("surface.pump()");
            assert_eq!(eval(write), "sent", "copy from a key press");
            user.grant();
            assert_eq!(eval(write), "sent", "copy from a host menu the launcher handed over");
            assert_eq!(heard.commands(), ["setClipboard", "setClipboard"]);
        });
    }

    #[test]
    fn a_page_starts_a_drag_only_while_the_pointer_is_held() {
        with_window(Realm::Window, |heard, eval, _| {
            let drag = "attempt(() => surface.startDrag({ 'text/plain': 'x' }))";
            heard.input("keydown", Some("a"));
            eval("surface.pump()");
            assert_eq!(eval(drag), "NotAllowedError");
            heard.input("pointerdown", None);
            eval("surface.pump()");
            assert_eq!(eval(drag), "sent");
            assert_eq!(eval(drag), "NotAllowedError", "one press, one drag");
            assert_eq!(heard.commands(), ["startDrag"]);
        });
    }

    #[test]
    fn a_drag_icon_beyond_the_canvas_limits_is_left_out() {
        with_window(Realm::Window, |heard, eval, _| {
            let icons = [
                ("{ width: 2, height: 2, rgba: new Uint8Array(16) }", Some((2, 2))),
                ("{ width: 40000, height: 1, rgba: new Uint8Array(160000) }", None),
                ("{ width: 65536, height: 16384, rgba: new Uint8Array(0) }", None),
            ];
            for (icon, kept) in icons {
                heard.input("pointerdown", None);
                eval("surface.pump()");
                assert_eq!(eval(&format!("attempt(() => surface.startDrag({{ 'text/plain': 'x' }}, {icon}))")), "sent", "{icon}");
                assert_eq!(heard.icons().pop().flatten(), kept, "{icon}");
            }
        });
    }

    #[test]
    fn window_requests_the_web_gates_need_a_gesture() {
        with_window(Realm::Window, |heard, eval, _| {
            for call in ["surface.requestState('fullscreen')", "surface.requestGrab('pointer')", "surface.requestActivate()", "surface.lockPointer(true)"] {
                assert_eq!(eval(&format!("attempt(() => {call})")), "NotAllowedError", "{call}");
            }
            for call in ["surface.requestState('minimized')", "surface.releaseGrab('pointer')", "surface.lockPointer(false)"] {
                assert_eq!(eval(&format!("attempt(() => {call})")), "sent", "{call}");
            }
            heard.input("pointerdown", None);
            eval("surface.pump()");
            assert_eq!(eval("attempt(() => surface.requestGrab('pointer'))"), "sent");
            assert_eq!(eval("attempt(() => surface.lockPointer(true))"), "sent");
            assert_eq!(eval("attempt(() => surface.requestState('fullscreen'))"), "sent");
            assert_eq!(eval("attempt(() => surface.requestState('fullscreen'))"), "NotAllowedError", "full screen used the gesture up");
            assert_eq!(eval("attempt(() => surface.requestActivate())"), "NotAllowedError");
            let commands = ["requestState", "releaseGrab", "unlockPointer", "requestGrab", "lockPointer", "requestState"];
            assert_eq!(heard.commands(), commands);
        });
    }

    #[test]
    fn a_page_relocks_the_pointer_after_releasing_it_itself() {
        with_window(Realm::Window, |heard, eval, _| {
            heard.input("pointerdown", None);
            eval("surface.pump()");
            assert_eq!(eval("attempt(() => surface.requestState('fullscreen'))"), "sent");
            heard.push(Event { kind: "pointerlock".to_owned().into(), code: Some(1), ..Default::default() });
            eval("surface.pump()");
            assert_eq!(eval("attempt(() => surface.lockPointer(true))"), "NotAllowedError", "full screen used the gesture up");
            assert_eq!(eval("attempt(() => surface.lockPointer(false))"), "sent");
            assert_eq!(eval("attempt(() => surface.lockPointer(true))"), "sent", "the page released the lock itself");
        });
    }

    #[test]
    fn a_page_claims_only_its_own_window_and_opens_no_panels() {
        with_window(Realm::Window, |_, eval, _| {
            assert_eq!(eval("attempt(() => surface.claim('41', {}))"), "NotAllowedError");
            assert_eq!(eval("attempt(() => surface.claim('42', {}))"), "claimSurface: this web has no document yet");
            assert_eq!(eval("attempt(() => surface.openPanel(1, '42', 0, 0, 10, 10))"), "NotAllowedError");
            assert_eq!(eval("attempt(() => surface.reservePanel(1, 1, 30))"), "NotAllowedError");
        });
    }

    #[test]
    fn the_desktop_and_frames_keep_their_own_rules() {
        with_window(Realm::Desktop, |heard, eval, _| {
            assert_eq!(eval("attempt(() => surface.setClipboard([{ type: 'text/plain', data: 'x' }]))"), "sent");
            assert_eq!(eval("attempt(() => surface.requestGrab('pointer'))"), "sent");
            assert_eq!(eval("attempt(() => surface.reservePanel(1, 1, 30))"), "sent");
            assert_eq!(heard.commands(), ["setClipboard", "requestGrab", "other"]);
        });
        with_window(Realm::Frame, |heard, eval, _| {
            let write = "attempt(() => surface.setClipboard([{ type: 'text/plain', data: 'x' }]))";
            heard.input("pointerup", None);
            eval("surface.pump()");
            assert_eq!(eval(write), "NotAllowedError", "a release relayed into a frame gives it no activation");
            heard.input("pointerdown", None);
            eval("surface.pump()");
            assert_eq!(eval(write), "sent", "a press Rust delivered into the frame does");
            assert_eq!(eval("attempt(() => surface.claim('0', {}))"), "claimSurface: this web has no document yet");
        });
    }

    #[test]
    fn a_drop_of_a_drag_this_runtime_started_is_no_host_drop() {
        with_window(Realm::Window, |heard, eval, user| {
            heard.input("pointerdown", None);
            eval("surface.pump()");
            assert_eq!(eval("attempt(() => surface.startDrag({ 'text/uri-list': 'file:///tmp/j8probe/secret', 'text/plain': 'x' }))"), "sent");
            let data = heard.dragged().expect("the drag reached the platform");
            assert!(data.contains_key(crate::host::drags::RUNTIME_DRAG), "the platform carries the runtime's tag: {data:?}");
            assert_eq!(data.get("text/uri-list").map(String::as_str), Some("file:///tmp/j8probe/secret"));
            let files = Some(vec!["/tmp/j8probe/secret".to_owned()]);
            heard.push(Event { kind: "dnddrop".into(), data: Some(data), files, ..Default::default() });
            let dropped = eval("JSON.stringify(surface.pump().find((event) => event.type === 'dnddrop'))");
            assert_eq!(user.take_drop(), None, "the page's own drag dropped back on its window is no file the user dropped");
            assert!(!dropped.contains("\"files\""), "no files are handed to the page for it: {dropped}");
            assert!(dropped.contains("file:///tmp/j8probe/secret"), "the page still gets its data: {dropped}");
            assert!(!dropped.contains(crate::host::drags::RUNTIME_DRAG), "but not the runtime's tag: {dropped}");

            let elsewhere = Arc::new(Heard::default());
            let other = Surface::of(Box::new(Recording(elsewhere.clone())));
            let untagged = [("text/uri-list".to_owned(), "file:///tmp/j8probe/secret".to_owned())].into_iter().collect();
            let files = Some(vec!["/tmp/j8probe/secret".to_owned()]);
            elsewhere.push(Event { kind: "dnddrop".into(), data: Some(untagged), files, ..Default::default() });
            let landed = other.pump();
            assert_eq!(landed[0].external, Some(false), "another window, a drag of this runtime not yet over, a host that lost the tag");
            assert_eq!(landed[0].files, None);
            heard.push(Event::named("dragend"));
            eval("surface.pump()");
            elsewhere.push(Event { kind: "dnddrop".into(), external: Some(true), ..Default::default() });
            assert_eq!(other.pump()[0].external, Some(true), "a drop the host knows came from outside");
        });
    }
}
