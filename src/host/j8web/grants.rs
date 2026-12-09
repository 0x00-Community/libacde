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

fn set_values<'s>(a: &mut Scope<'s, '_>, target: JsObject<'s>, values: crate::host::binding::Values, name: &str) {
    if super::dom::set_values(a, target, values).is_err() {
        _ = a.take_exception();
        log::error!("j8: the {name} constants could not be installed");
    }
}

pub(super) fn install<'s>(a: &mut Scope<'s, '_>, grants: Grants) {
    let natives = j8::Glue::natives(a);
    if let Some(platform) = super::with_start(|s| s.platform.clone()) {
        crate::host::webnative::adopt(grants.app.clone(), platform, grants.claim, grants.dialogs.clone());
    }
    crate::host::activation::adopt(grants.user.clone());
    let ended = crate::host::webnative::page_stopping()
        .map(|stopping| -> crate::host::offload::Ended { std::sync::Arc::new(move || stopping.load(std::sync::atomic::Ordering::SeqCst)) });
    crate::host::crypto::adopt(grants.seal.clone(), ended);
    add(a, natives, "surface", crate::host::webnative::SURFACE);
    add(a, natives, "dialog", crate::host::webnative::DIALOG);
    if grants.capture.any() {
        crate::host::capture::adopt(grants.capture, grants.app.as_deref());
        add(a, natives, "capture", crate::host::capture::CAPTURE);
    }
    crate::host::device::adopt(grants.idle);
    add(a, natives, "device", crate::host::device::DEVICE);
    let audio = add(a, natives, "audio", crate::host::audio::AUDIO);
    set_values(a, audio, crate::host::audio::values(), "audio");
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
    if let Some(lease) = grants.storage.and_then(crate::host::storage::adopt) {
        let storage = add(a, natives, "storage", crate::host::storage::STORAGE);
        _ = add(a, storage, "local", crate::host::storage::LOCAL);
        crate::host::storage::idb::adopt(lease.clone());
        _ = add(a, storage, "idb", crate::host::storage::idb::IDB);
        crate::host::storage::caches::adopt(lease);
        _ = add(a, storage, "caches", crate::host::storage::caches::CACHES);
    }
    add(a, natives, "cookies", crate::host::storage::COOKIES);
    if let Some(workspace) = grants.fs {
        crate::host::capabilities::fs::adopt(workspace);
        _ = add(a, natives, "fs", crate::host::capabilities::fs::FS);
    }
    if let Some((display, power)) = grants.display {
        crate::host::capabilities::hardware::display::adopt(display, power);
        _ = add(a, natives, "display", crate::host::capabilities::hardware::display::DISPLAY);
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Some(access) = grants.system {
        let values = crate::host::capabilities::system::adopt(access);
        let system = add(a, natives, "system", crate::host::capabilities::system::SYSTEM);
        set_values(a, system, values, "system");
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Some(processes) = grants.processes {
        let values = crate::host::capabilities::processes::adopt(processes);
        let object = add(a, natives, "processes", crate::host::capabilities::processes::PROCESSES);
        set_values(a, object, values, "processes");
    }
    #[cfg(target_os = "linux")]
    if let Some(power) = grants.power {
        crate::host::capabilities::hardware::power::adopt(power);
        add(a, natives, "power", crate::host::capabilities::hardware::power::POWER);
    }
    #[cfg(target_os = "linux")]
    if let Some(sounds) = grants.audio {
        crate::host::capabilities::hardware::sound::adopt(sounds);
        add(a, natives, "sound", crate::host::capabilities::hardware::sound::SOUND);
    }
    #[cfg(target_os = "linux")]
    if let Some(devices) = grants.devices {
        crate::host::capabilities::hardware::devices::adopt(devices);
        add(a, natives, "devices", crate::host::capabilities::hardware::devices::DEVICES);
    }
    #[cfg(target_os = "linux")]
    if let Some(bluetooth) = grants.bluetooth {
        crate::host::capabilities::hardware::bluetooth::adopt(bluetooth);
        add(a, natives, "bluetooth", crate::host::capabilities::hardware::bluetooth::BLUETOOTH);
    }
    if let Some(input) = grants.input {
        crate::host::capabilities::hardware::input::adopt(input);
        add(a, natives, "input", crate::host::capabilities::hardware::input::INPUT);
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Some(networks) = grants.network {
        crate::host::capabilities::network::adopt(networks);
        add(a, natives, "network", crate::host::capabilities::network::NETWORK);
    }
    #[cfg(target_os = "linux")]
    if let Some(office) = grants.office {
        crate::host::capabilities::office::adopt(office);
        add(a, natives, "office", crate::host::capabilities::office::OFFICE);
    }
    if let Some(terminals) = grants.terminal {
        crate::host::capabilities::terminal::adopt(terminals);
        add(a, natives, "terminal", crate::host::capabilities::terminal::TERMINAL);
    }
    add(a, natives, "webgl", crate::host::webgl::WEBGL);
    add(a, natives, "codecs", crate::host::codecs::CODECS);
    add(a, natives, "iframes", crate::host::iframe::IFRAMES);
}

pub(super) fn clear() {
    crate::host::codecs::clear();
    crate::host::crypto::clear();
    crate::host::iframe::clear();
    crate::host::webnative::clear();
    crate::host::activation::clear();
    crate::host::webgl::clear();
    crate::host::audio::clear();
    crate::host::capture::clear();
    crate::host::device::clear();
    crate::host::backend::clear();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    crate::host::webgpu::clear();
    crate::host::storage::idb::clear();
    crate::host::storage::caches::clear();
    crate::host::storage::clear();
    crate::host::capabilities::hardware::display::clear();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    crate::host::capabilities::processes::clear();
    #[cfg(target_os = "linux")]
    crate::host::capabilities::hardware::power::clear();
    #[cfg(target_os = "linux")]
    crate::host::capabilities::hardware::sound::clear();
    #[cfg(target_os = "linux")]
    crate::host::capabilities::hardware::devices::clear();
    #[cfg(target_os = "linux")]
    crate::host::capabilities::hardware::bluetooth::clear();
    crate::host::capabilities::hardware::input::clear();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    crate::host::capabilities::network::clear();
    #[cfg(target_os = "linux")]
    crate::host::capabilities::office::clear();
    crate::host::capabilities::terminal::clear();
}
