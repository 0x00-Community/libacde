use std::ffi::CStr;

use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_io_kit::{
    IOIteratorNext, IOObjectRelease, IOPSCopyPowerSourcesInfo, IOPSCopyPowerSourcesList, IOPSGetPowerSourceDescription, IORegistryEntryCreateCFProperties,
    IOServiceGetMatchingServices, IOServiceMatching, io_iterator_t, kIOMainPortDefault,
};

pub(super) type Properties = CFDictionary<CFString, CFType>;

pub(super) fn number(dict: &Properties, key: &str) -> Option<i64> {
    dict.get(&CFString::from_str(key))?.downcast::<CFNumber>().ok()?.as_i64()
}

pub(super) fn flag(dict: &Properties, key: &str) -> Option<bool> {
    Some(dict.get(&CFString::from_str(key))?.downcast::<CFBoolean>().ok()?.as_bool())
}

pub(super) fn text(dict: &Properties, key: &str) -> Option<String> {
    Some(dict.get(&CFString::from_str(key))?.downcast::<CFString>().ok()?.to_string())
}

pub(super) fn child(dict: &Properties, key: &str) -> Option<CFRetained<Properties>> {
    let found = dict.get(&CFString::from_str(key))?.downcast::<CFDictionary>().ok()?;
    Some(unsafe { CFRetained::cast_unchecked(found) })
}

pub(super) fn each_service(class: &CStr, mut visit: impl FnMut(&Properties)) {
    let Some(matching) = (unsafe { IOServiceMatching(class.as_ptr()) }) else { return };
    let matching: CFRetained<CFDictionary> = unsafe { CFRetained::cast_unchecked(matching) };
    let mut iterator: io_iterator_t = 0;
    if unsafe { IOServiceGetMatchingServices(kIOMainPortDefault, Some(matching), &mut iterator) } != 0 {
        return;
    }
    loop {
        let service = IOIteratorNext(iterator);
        if service == 0 {
            break;
        }
        let mut properties = std::ptr::null_mut();
        let read = unsafe { IORegistryEntryCreateCFProperties(service, &mut properties, None, 0) };
        IOObjectRelease(service);
        if read != 0 || properties.is_null() {
            continue;
        }
        let Some(properties) = std::ptr::NonNull::new(properties) else { continue };
        let properties: CFRetained<Properties> = unsafe { CFRetained::from_raw(properties.cast()) };
        visit(&properties);
    }
    IOObjectRelease(iterator);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Battery {
    pub(super) percent: f64,
    pub(super) charging: bool,
    pub(super) external: bool,
    pub(super) watts: Option<f64>,
    pub(super) to_full_minutes: Option<i64>,
    pub(super) to_empty_minutes: Option<i64>,
}

pub(super) fn battery() -> Option<Battery> {
    let info = IOPSCopyPowerSourcesInfo()?;
    let list = unsafe { IOPSCopyPowerSourcesList(Some(&info)) }?;
    let list: CFRetained<CFArray<CFType>> = unsafe { CFRetained::cast_unchecked(list) };
    (0..list.len()).find_map(|at| {
        let source = list.get(at)?;
        let description = unsafe { IOPSGetPowerSourceDescription(Some(&info), Some(&source)) }?;
        let description: CFRetained<Properties> = unsafe { CFRetained::cast_unchecked(description) };
        battery_of(&description)
    })
}

fn battery_of(description: &Properties) -> Option<Battery> {
    if text(description, "Type").as_deref() != Some("InternalBattery") || flag(description, "Is Present") == Some(false) {
        return None;
    }
    let current = number(description, "Current Capacity")? as f64;
    let max = number(description, "Max Capacity").filter(|m| *m > 0)? as f64;
    let milliamps = number(description, "Current");
    let millivolts = number(description, "Voltage");
    let minutes = |key: &str| number(description, key).filter(|m| *m >= 0);
    Some(Battery {
        percent: (current * 100.0 / max).clamp(0.0, 100.0),
        charging: flag(description, "Is Charging") == Some(true),
        external: text(description, "Power Source State").as_deref() == Some("AC Power"),
        watts: milliamps.zip(millivolts).map(|(a, v)| (a as f64 * v as f64 / 1_000_000.0).abs()),
        to_full_minutes: minutes("Time to Full Charge"),
        to_empty_minutes: minutes("Time to Empty"),
    })
}
