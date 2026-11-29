use j8::frame::{JsObject, Scope};

use crate::host::web::Grants;

fn add<'s>(a: &mut Scope<'s, '_>, target: JsObject<'s>, name: &str, table: &'static crate::host::binding::Table) -> JsObject<'s> {
    let object = a.object();
    let installed = super::dom::install(a, object, table).and_then(|()| a.set_named(target.into(), name, object.into()));
    if installed.is_err() {
        _ = a.take_exception();
        log::error!("j8: the {name} natives could not be installed");
    }
    object
}

pub(super) fn install<'s>(a: &mut Scope<'s, '_>, grants: Grants) {
    let natives = j8::Glue::natives(a);
    if let Some(platform) = super::with_start(|s| s.platform.clone()) {
        crate::host::webnative::adopt(grants.app.clone(), platform);
    }
    add(a, natives, "surface", crate::host::webnative::SURFACE);
    if grants.capture.any() {
        crate::host::capture::adopt(grants.capture, grants.app.as_deref());
        add(a, natives, "capture", crate::host::capture::CAPTURE);
    }
    add(a, natives, "device", crate::host::device::DEVICE);
    #[cfg(target_os = "linux")]
    add(a, natives, "ime", crate::host::webnative::IME);
    let audio = add(a, natives, "audio", crate::host::audio::AUDIO);
    if super::dom::set_values(a, audio, crate::host::audio::values()).is_err() {
        _ = a.take_exception();
        log::error!("j8: the audio constants could not be installed");
    }
    crate::host::backend::adopt(grants.backend);
    add(a, natives, "backend", crate::host::backend::BACKEND);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let gpu = add(a, natives, "gpu", crate::host::webgpu::GPU);
        if super::dom::install(a, gpu, crate::host::webgpu::CANVAS).is_err() {
            _ = a.take_exception();
            log::error!("j8: the gpu canvas natives could not be installed");
        }
    }
    crate::host::picker::adopt_picker(grants.picker);
    _ = add(a, natives, "picker", crate::host::picker::PICKER_NATIVES);
    if let Some(place) = grants.storage {
        let lease = crate::host::storage::adopt(place);
        let storage = add(a, natives, "storage", crate::host::storage::STORAGE);
        _ = add(a, storage, "local", crate::host::storage::LOCAL);
        crate::host::idb::adopt(lease.clone());
        _ = add(a, storage, "idb", crate::host::idb::IDB);
        crate::host::caches::adopt(lease);
        _ = add(a, storage, "caches", crate::host::caches::CACHES);
        _ = add(a, storage, "cookies", crate::host::storage::COOKIES);
    }
    if let Some(workspace) = grants.fs {
        crate::host::fs::adopt(workspace);
        _ = add(a, natives, "fs", crate::host::fs::FS);
    }
    #[cfg(target_os = "linux")]
    if let Some((display, power)) = grants.display {
        crate::host::display::adopt(display, power);
        _ = add(a, natives, "display", crate::host::display::DISPLAY);
    }
    #[cfg(target_os = "linux")]
    if grants.system {
        add(a, natives, "system", crate::host::system::SYSTEM);
    }
    #[cfg(target_os = "linux")]
    if let Some(power) = grants.power {
        crate::host::power::adopt(power);
        add(a, natives, "power", crate::host::power::POWER);
    }
    #[cfg(target_os = "linux")]
    if let Some(sounds) = grants.audio {
        crate::host::sound::adopt(sounds);
        add(a, natives, "sound", crate::host::sound::SOUND);
    }
    #[cfg(target_os = "linux")]
    if let Some(devices) = grants.devices {
        crate::host::devices::adopt(devices);
        add(a, natives, "devices", crate::host::devices::DEVICES);
    }
    #[cfg(target_os = "linux")]
    if let Some(bluetooth) = grants.bluetooth {
        crate::host::bluetooth::adopt(bluetooth);
        add(a, natives, "bluetooth", crate::host::bluetooth::BLUETOOTH);
    }
    if let Some(input) = grants.input {
        crate::host::input::adopt(input);
        add(a, natives, "input", crate::host::input::INPUT);
    }
    #[cfg(target_os = "linux")]
    if let Some(networks) = grants.network {
        crate::host::network::adopt(networks);
        add(a, natives, "network", crate::host::network::NETWORK);
    }
    #[cfg(target_os = "linux")]
    if let Some(office) = grants.office {
        crate::host::office::adopt(office);
        add(a, natives, "office", crate::host::office::OFFICE);
    }
    if let Some(terminals) = grants.terminal {
        crate::host::terminal::adopt(terminals);
        add(a, natives, "terminal", crate::host::terminal::TERMINAL);
    }
    add(a, natives, "webgl", crate::host::webgl::WEBGL);
    add(a, natives, "iframes", crate::host::iframe::IFRAMES);
}

pub(super) fn clear() {
    crate::host::iframe::clear();
    crate::host::webnative::clear();
    crate::host::webgl::clear();
    crate::host::audio::clear();
    crate::host::capture::clear();
    crate::host::device::clear();
    crate::host::backend::clear();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    crate::host::webgpu::clear();
    crate::host::idb::clear();
    crate::host::caches::clear();
    crate::host::storage::clear();
    #[cfg(target_os = "linux")]
    crate::host::display::clear();
    #[cfg(target_os = "linux")]
    crate::host::power::clear();
    #[cfg(target_os = "linux")]
    crate::host::sound::clear();
    #[cfg(target_os = "linux")]
    crate::host::devices::clear();
    #[cfg(target_os = "linux")]
    crate::host::bluetooth::clear();
    crate::host::input::clear();
    #[cfg(target_os = "linux")]
    crate::host::network::clear();
    #[cfg(target_os = "linux")]
    crate::host::office::clear();
    crate::host::terminal::clear();
}
