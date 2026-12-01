use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr::{NonNull, null_mut};
use std::sync::mpsc::{self, Sender};

use dispatch2::{DispatchQueue, DispatchRetained};
use napi::Result;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_wlan::{CWChannelBand, CWEventDelegate, CWEventType, CWInterface, CWNetwork, CWSecurity, CWWiFiClient};
use objc2_foundation::{NSInteger, NSObject, NSObjectProtocol, NSString};
use objc2_io_kit::{
    IOBSDNameMatching, IOObjectRelease, IORegistryEntrySearchCFProperty, IOServiceGetMatchingService, kIOMainPortDefault, kIORegistryIterateParents,
    kIORegistryIterateRecursively, kIOServicePlane,
};
use objc2_system_configuration::{
    SCDynamicStore, SCDynamicStoreContext, SCNetworkService, SCNetworkSet, SCPreferences, kSCNetworkInterfaceTypeEthernet, kSCNetworkInterfaceTypeIEEE80211,
};
use serde_json::{Map, Value, json};

use super::location;
use super::{NetCall, SETTLE};
use crate::runtime::failure;

const READ: [&str; 2] = ["State:/Network/Global/IPv[46]", "State:/Network/Interface/[^/]+/(Link|IPv4|IPv6|CaptiveNetwork)"];
const WATCH_KEYS: [&str; 3] = ["State:/Network/Global/IPv4", "State:/Network/Global/IPv6", "State:/Network/Interface"];
const WATCH_PATTERNS: [&str; 2] = ["State:/Network/Interface/[^/]+/(Link|IPv4|IPv6|AirPort|CaptiveNetwork)", "Setup:/Network/(Global/IPv4|Service/.*)"];
const WIFI_EVENTS: [CWEventType; 6] = [
    CWEventType::PowerDidChange,
    CWEventType::SSIDDidChange,
    CWEventType::BSSIDDidChange,
    CWEventType::LinkDidChange,
    CWEventType::LinkQualityDidChange,
    CWEventType::ModeDidChange,
];
const OPEN: [CWSecurity; 3] = [CWSecurity::None, CWSecurity::OWE, CWSecurity::OWETransition];
const PERSONAL: [CWSecurity; 7] = [
    CWSecurity::WEP,
    CWSecurity::WPAPersonal,
    CWSecurity::WPAPersonalMixed,
    CWSecurity::WPA2Personal,
    CWSecurity::Personal,
    CWSecurity::WPA3Personal,
    CWSecurity::WPA3Transition,
];
const ENTERPRISE: [CWSecurity; 6] = [
    CWSecurity::DynamicWEP,
    CWSecurity::WPAEnterprise,
    CWSecurity::WPAEnterpriseMixed,
    CWSecurity::WPA2Enterprise,
    CWSecurity::Enterprise,
    CWSecurity::WPA3Enterprise,
];
const HIDDEN: [&str; 2] = ["HiddenConfiguration", "HiddenInterface"];
const SETTINGS: [(&str, &str); 3] = [
    ("network", "x-apple.systempreferences:com.apple.Network-Settings.extension"),
    ("wifi", "x-apple.systempreferences:com.apple.wifi-settings-extension"),
    ("location", "x-apple.systempreferences:com.apple.preference.security?Privacy_LocationServices"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Security {
    Open,
    Personal,
    Enterprise,
}

impl Security {
    fn of(supported: &[CWSecurity]) -> Self {
        let any = |kinds: &[CWSecurity]| kinds.iter().any(|kind| supported.contains(kind));
        if any(&OPEN) {
            Self::Open
        } else if !any(&PERSONAL) && any(&ENTERPRISE) {
            Self::Enterprise
        } else {
            Self::Personal
        }
    }
}

#[derive(Clone, Debug)]
struct Seen {
    ssid: String,
    rssi: i64,
    security: Security,
    band: &'static str,
}

#[derive(Clone, Debug)]
struct Service {
    id: String,
    name: String,
    iface: String,
    wifi: bool,
    enabled: bool,
}

#[derive(Clone, Debug)]
struct Wifi {
    iface: String,
    power: bool,
    ssid: Option<String>,
    rssi: i64,
}

#[derive(Default)]
struct Snapshot {
    store: Map<String, Value>,
    services: Vec<Service>,
    links: HashMap<String, u64>,
    wifi: Option<Wifi>,
}

#[derive(Debug, PartialEq, Eq)]
enum Target {
    Wifi,
}

fn strength(rssi: i64) -> u8 {
    if rssi >= 0 { 0 } else { ((rssi + 100) * 2).clamp(0, 100) as u8 }
}

fn band(band: CWChannelBand) -> &'static str {
    match band {
        CWChannelBand::Band6GHz => "6GHz",
        CWChannelBand::Band5GHz => "5GHz",
        _ => "2.4GHz",
    }
}

fn prefix(mask: &str) -> Option<u32> {
    let mask: std::net::Ipv4Addr = mask.parse().ok()?;
    Some(u32::from(mask).count_ones())
}

fn key<'a>(store: &'a Map<String, Value>, iface: &str, what: &str) -> Option<&'a Value> {
    store.get(&format!("State:/Network/Interface/{iface}/{what}"))
}

fn ip4(store: &Map<String, Value>, iface: &str) -> Option<String> {
    let ipv4 = key(store, iface, "IPv4")?;
    let address = ipv4.get("Addresses")?.get(0)?.as_str()?;
    match ipv4.get("SubnetMasks").and_then(|m| m.get(0)).and_then(Value::as_str).and_then(prefix) {
        Some(bits) => Some(format!("{address}/{bits}")),
        None => Some(address.to_owned()),
    }
}

fn addressed(store: &Map<String, Value>, iface: &str) -> bool {
    let routable = |address: &Value| address.as_str().is_some_and(|a| !a.to_ascii_lowercase().starts_with("fe80:"));
    let any = |what: &str, check: &dyn Fn(&Value) -> bool| {
        key(store, iface, what).and_then(|v| v.get("Addresses")).and_then(Value::as_array).is_some_and(|all| all.iter().any(check))
    };
    any("IPv4", &|_| true) || any("IPv6", &routable)
}

fn link(store: &Map<String, Value>, iface: &str) -> Option<bool> {
    key(store, iface, "Link")?.get("Active")?.as_bool()
}

fn device_state(enabled: bool, powered: Option<bool>, link: Option<bool>, addressed: bool) -> &'static str {
    match (enabled, powered, link) {
        (false, _, _) => "unmanaged",
        (true, Some(false), _) => "unavailable",
        (true, _, Some(true)) if addressed => "connected",
        (true, _, Some(true)) => "connecting",
        _ => "disconnected",
    }
}

fn captive(store: &Map<String, Value>, iface: &str) -> bool {
    key(store, iface, "CaptiveNetwork").is_some_and(|c| c.get("WaitingOnUI").and_then(Value::as_bool) == Some(true) || c.get("URL").is_some())
}

fn primary_iface(store: &Map<String, Value>) -> Option<&str> {
    ["State:/Network/Global/IPv4", "State:/Network/Global/IPv6"].iter().find_map(|global| store.get(*global)?.get("PrimaryInterface")?.as_str())
}

fn primary_kind(iface: &str, devices: &[Value]) -> Value {
    if let Some(device) = devices.iter().find(|d| d["iface"] == iface) {
        return device["type"].clone();
    }
    let vpn = ["utun", "ipsec", "ppp"].iter().any(|p| iface.starts_with(p));
    json!(if vpn {
        "vpn"
    } else if iface.starts_with("bridge") {
        "bridge"
    } else {
        "other"
    })
}

fn connectivity(primary: Option<&str>, captive: bool, any_addressed: bool) -> &'static str {
    match primary {
        Some(_) if captive => "portal",
        Some(_) => "full",
        None if any_addressed => "limited",
        None => "none",
    }
}

fn assemble(snapshot: &Snapshot) -> Value {
    let store = &snapshot.store;
    let wifi = snapshot.wifi.as_ref();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut devices: Vec<Value> = Vec::new();
    for service in &snapshot.services {
        let iface = service.iface.as_str();
        let present = snapshot.links.contains_key(iface) || wifi.is_some_and(|w| w.iface == iface);
        if !present || !seen.insert(iface) {
            continue;
        }
        let here = wifi.filter(|w| service.wifi && w.iface == iface);
        let link = link(store, iface);
        let state = device_state(service.enabled, here.map(|w| w.power), link, addressed(store, iface));
        let connected = state == "connected";
        let ssid = here.and_then(|w| w.ssid.clone());
        let connection = if service.wifi { ssid.clone().filter(|_| connected) } else { connected.then(|| service.name.clone()) };
        let mut device = json!({
            "iface": iface,
            "type": if service.wifi { "wifi" } else { "ethernet" },
            "state": state,
            "connection": connection,
            "ip4": ip4(store, iface),
        });
        if service.wifi {
            if let Some(ssid) = ssid.filter(|_| link == Some(true)) {
                device["ssid"] = json!(ssid);
            }
            if let Some(w) = here.filter(|w| link == Some(true) && w.rssi < 0) {
                device["strength"] = json!(strength(w.rssi));
            }
        } else {
            device["carrier"] = json!(link == Some(true));
            device["speed"] = json!(snapshot.links.get(iface).map_or(0, |baud| baud / 1_000_000));
            device["switchable"] = json!(false);
        }
        devices.push(device);
    }
    let primary = primary_iface(store);
    let any_addressed = devices.iter().any(|d| d["state"] == "connected");
    let reach = connectivity(primary, primary.is_some_and(|iface| captive(store, iface)), any_addressed);
    json!({
        "wifiEnabled": wifi.is_some_and(|w| w.power),
        "connectivity": reach,
        "primary": primary.map_or(Value::Null, |iface| primary_kind(iface, &devices)),
        "devices": devices,
    })
}

fn listing(seen: Vec<Seen>, active: Option<&str>, saved: &[String]) -> Value {
    let mut best: Vec<Seen> = Vec::new();
    for network in seen.into_iter().filter(|n| !n.ssid.is_empty()) {
        match best.iter_mut().find(|b| b.ssid == network.ssid) {
            Some(b) if b.rssi >= network.rssi => {}
            Some(b) => *b = network,
            None => best.push(network),
        }
    }
    best.sort_by_key(|n| std::cmp::Reverse(n.rssi));
    best.into_iter()
        .map(|n| {
            json!({
                "ssid": n.ssid,
                "strength": strength(n.rssi),
                "secure": n.security != Security::Open,
                "band": n.band,
                "active": active == Some(n.ssid.as_str()),
                "saved": saved.contains(&n.ssid),
            })
        })
        .collect()
}

fn join_password<'a>(ssid: &str, found: Option<Security>, saved: bool, password: Option<&'a str>) -> Result<Option<&'a str>> {
    match found {
        None => Err(failure("not_in_range", &format!("{ssid} is not in range"))),
        Some(Security::Enterprise) => Err(failure("unsupported", &format!("{ssid} is an enterprise (802.1X) network: join it in macOS Wi-Fi settings"))),
        Some(Security::Open) => Ok(None),
        Some(Security::Personal) if password.is_none() && !saved => Err(failure("password_required", &format!("{ssid} needs a password"))),
        Some(Security::Personal) => Ok(password),
    }
}

fn join_failed(ssid: &str, security: Security, password: Option<&str>, why: &str) -> napi::Error {
    if security == Security::Personal && password.is_none() {
        return failure("password_required", &format!("{ssid} needs a password: {why}"));
    }
    failure("network_failed", &format!("could not join {ssid}: {why}"))
}

fn preferred<'a>(profiles: &[String], seen: &'a [Seen]) -> Option<&'a Seen> {
    profiles.iter().find_map(|ssid| seen.iter().filter(|n| &n.ssid == ssid).max_by_key(|n| n.rssi))
}

fn target(iface: &str, wifi: Option<&str>, services: &[Service], verb: &str) -> Result<Target> {
    if wifi == Some(iface) {
        return Ok(Target::Wifi);
    }
    if services.iter().any(|s| !s.wifi && s.iface == iface) {
        return Err(failure("unsupported", &format!("macOS does not let programs {verb} wired network {iface}: use macOS Network settings")));
    }
    Err(failure("no_device", &format!("no device {iface}")))
}

fn settings_url(pane: &str) -> Result<&'static str> {
    SETTINGS
        .iter()
        .find(|(name, _)| *name == pane)
        .map(|(_, url)| *url)
        .ok_or_else(|| failure("bad_request", &format!("no settings pane {pane:?} (network, wifi, location)")))
}

fn json_of(value: &CFType) -> Value {
    if let Some(text) = value.downcast_ref::<CFString>() {
        return json!(text.to_string());
    }
    if let Some(flag) = value.downcast_ref::<CFBoolean>() {
        return json!(flag.as_bool());
    }
    if let Some(number) = value.downcast_ref::<CFNumber>() {
        return number.as_i64().map(Value::from).or_else(|| number.as_f64().map(Value::from)).unwrap_or(Value::Null);
    }
    if let Some(array) = value.downcast_ref::<CFArray>() {
        let array = unsafe { array.cast_unchecked::<CFType>() };
        return Value::Array(array.iter().map(|item| json_of(&item)).collect());
    }
    if let Some(dictionary) = value.downcast_ref::<CFDictionary>() {
        let (keys, values) = unsafe { dictionary.cast_unchecked::<CFType, CFType>() }.to_vecs();
        let entries = keys.iter().zip(values.iter()).filter_map(|(k, v)| Some((k.downcast_ref::<CFString>()?.to_string(), json_of(v))));
        return Value::Object(entries.collect());
    }
    Value::Null
}

fn strings(items: &[&str]) -> CFRetained<CFArray<CFString>> {
    let items: Vec<CFRetained<CFString>> = items.iter().map(|item| CFString::from_str(item)).collect();
    CFArray::from_retained_objects(&items)
}

fn store_values() -> Map<String, Value> {
    let Some(store) = (unsafe { SCDynamicStore::new(None, &CFString::from_static_str("acde-network"), None, null_mut()) }) else { return Map::new() };
    let patterns = strings(&READ);
    match unsafe { SCDynamicStore::multiple(Some(&store), None, Some(patterns.as_opaque())) } {
        Some(values) => match json_of(&values) {
            Value::Object(values) => values,
            _ => Map::new(),
        },
        None => Map::new(),
    }
}

fn services() -> Vec<Service> {
    let Some(prefs) = SCPreferences::new(None, &CFString::from_static_str("acde-network"), None) else { return Vec::new() };
    let Some(set) = SCNetworkSet::current(&prefs) else { return Vec::new() };
    let order: Vec<String> =
        set.service_order().map_or_else(Vec::new, |order| unsafe { order.cast_unchecked::<CFString>() }.iter().map(|id| id.to_string()).collect());
    let Some(all) = set.services() else { return Vec::new() };
    let (ethernet, wifi) = unsafe { (kSCNetworkInterfaceTypeEthernet, kSCNetworkInterfaceTypeIEEE80211) };
    let mut out: Vec<Service> = unsafe { all.cast_unchecked::<SCNetworkService>() }
        .iter()
        .filter_map(|service| {
            let interface = service.interface()?;
            let kind = interface.interface_type()?;
            let is_wifi = *kind == *wifi;
            if !is_wifi && *kind != *ethernet {
                return None;
            }
            let iface = interface.bsd_name()?.to_string();
            if hidden(&iface) {
                return None;
            }
            Some(Service {
                id: service.service_id()?.to_string(),
                name: service.name().map(|name| name.to_string()).unwrap_or_default(),
                iface,
                wifi: is_wifi,
                enabled: service.enabled(),
            })
        })
        .collect();
    out.sort_by_key(|service| order.iter().position(|id| *id == service.id).unwrap_or(usize::MAX));
    out
}

fn hidden(iface: &str) -> bool {
    let Ok(name) = CString::new(iface) else { return false };
    let Some(matching) = (unsafe { IOBSDNameMatching(kIOMainPortDefault, 0, name.as_ptr()) }) else { return false };
    let matching: CFRetained<CFDictionary> = unsafe { CFRetained::cast_unchecked(matching) };
    let service = unsafe { IOServiceGetMatchingService(kIOMainPortDefault, Some(matching)) };
    if service == 0 {
        return false;
    }
    let mut plane = [0 as c_char; 128];
    for (to, from) in plane.iter_mut().zip(kIOServicePlane.to_bytes()) {
        *to = *from as c_char;
    }
    let hidden = HIDDEN.iter().any(|key| {
        let found = unsafe {
            IORegistryEntrySearchCFProperty(
                service,
                &mut plane,
                Some(&CFString::from_str(key)),
                None,
                kIORegistryIterateRecursively | kIORegistryIterateParents,
            )
        };
        found.and_then(|value| value.downcast::<CFBoolean>().ok()).is_some_and(|flag| flag.as_bool())
    });
    IOObjectRelease(service);
    hidden
}

fn links() -> HashMap<String, u64> {
    let mut out = HashMap::new();
    let mut head: *mut libc::ifaddrs = null_mut();
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return out;
    }
    let mut at = head;
    while let Some(entry) = unsafe { at.as_ref() } {
        at = entry.ifa_next;
        let Some(address) = (unsafe { entry.ifa_addr.as_ref() }) else { continue };
        if i32::from(address.sa_family) != libc::AF_LINK || entry.ifa_data.is_null() {
            continue;
        }
        let name = unsafe { CStr::from_ptr(entry.ifa_name) }.to_string_lossy().into_owned();
        let data = unsafe { &*entry.ifa_data.cast::<libc::if_data>() };
        out.insert(name, u64::from(data.ifi_baudrate));
    }
    unsafe { libc::freeifaddrs(head) };
    out
}

fn wifi_interface() -> Option<Retained<CWInterface>> {
    unsafe { CWWiFiClient::sharedWiFiClient().interface() }
}

fn wifi_now() -> Option<Wifi> {
    let interface = wifi_interface()?;
    unsafe {
        Some(Wifi {
            iface: interface.interfaceName()?.to_string(),
            power: interface.powerOn(),
            ssid: interface.ssid().map(|ssid| ssid.to_string()).filter(|ssid| !ssid.is_empty()),
            rssi: interface.rssiValue() as i64,
        })
    }
}

fn security_of(network: &CWNetwork) -> Security {
    let supported: Vec<CWSecurity> =
        OPEN.iter().chain(&PERSONAL).chain(&ENTERPRISE).copied().filter(|kind| unsafe { network.supportsSecurity(*kind) }).collect();
    Security::of(&supported)
}

fn seen_of(network: &CWNetwork) -> Option<Seen> {
    unsafe {
        Some(Seen {
            ssid: network.ssid()?.to_string(),
            rssi: network.rssiValue() as i64,
            security: security_of(network),
            band: network.wlanChannel().map_or("2.4GHz", |channel| band(channel.channelBand())),
        })
    }
}

fn saved(interface: &CWInterface) -> Vec<String> {
    let Some(configuration) = (unsafe { interface.configuration() }) else { return Vec::new() };
    unsafe { configuration.networkProfiles() }.array().iter().filter_map(|profile| unsafe { profile.ssid() }.map(|ssid| ssid.to_string())).collect()
}

fn scan(interface: &CWInterface, name: Option<&str>) -> Result<Vec<(Seen, Retained<CWNetwork>)>> {
    let name = name.map(NSString::from_str);
    let found = unsafe { interface.scanForNetworksWithName_error(name.as_deref()) }
        .map_err(|e| failure("network_failed", &format!("Wi-Fi scan: {}", e.localizedDescription())))?;
    Ok(found.iter().filter_map(|network| Some((seen_of(&network)?, network))).collect())
}

fn usable(interface: &CWInterface) -> Result<()> {
    location::granted()?;
    if !unsafe { interface.powerOn() } {
        return Err(failure("wifi_off", "Wi-Fi is off"));
    }
    Ok(())
}

fn associate(interface: &CWInterface, ssid: &str, security: Security, network: &CWNetwork, password: Option<&str>) -> Result<()> {
    let secret = password.map(NSString::from_str);
    unsafe { interface.associateToNetwork_password_error(network, secret.as_deref()) }
        .map_err(|e| join_failed(ssid, security, password, &e.localizedDescription().to_string()))
}

fn no_wifi() -> napi::Error {
    failure("no_wifi", "this computer has no Wi-Fi")
}

#[derive(Clone, Copy)]
enum Signal {
    Changed,
    Reconnect,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "AcdeNetworkWifiEvents"]
    #[ivars = Sender<Signal>]
    struct Events;

    unsafe impl NSObjectProtocol for Events {}

    unsafe impl CWEventDelegate for Events {
        #[unsafe(method(clientConnectionInterrupted))]
        fn interrupted(&self) {
            _ = self.ivars().send(Signal::Reconnect);
        }

        #[unsafe(method(powerStateDidChangeForWiFiInterfaceWithName:))]
        fn power(&self, _iface: &NSString) {
            _ = self.ivars().send(Signal::Changed);
        }

        #[unsafe(method(ssidDidChangeForWiFiInterfaceWithName:))]
        fn ssid(&self, _iface: &NSString) {
            _ = self.ivars().send(Signal::Changed);
        }

        #[unsafe(method(bssidDidChangeForWiFiInterfaceWithName:))]
        fn bssid(&self, _iface: &NSString) {
            _ = self.ivars().send(Signal::Changed);
        }

        #[unsafe(method(linkDidChangeForWiFiInterfaceWithName:))]
        fn link(&self, _iface: &NSString) {
            _ = self.ivars().send(Signal::Changed);
        }

        #[unsafe(method(linkQualityDidChangeForWiFiInterfaceWithName:rssi:transmitRate:))]
        fn quality(&self, _iface: &NSString, _rssi: NSInteger, _rate: f64) {
            _ = self.ivars().send(Signal::Changed);
        }

        #[unsafe(method(modeDidChangeForWiFiInterfaceWithName:))]
        fn mode(&self, _iface: &NSString) {
            _ = self.ivars().send(Signal::Changed);
        }
    }
);

impl Events {
    fn new(signals: Sender<Signal>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(signals);
        unsafe { msg_send![super(this), init] }
    }
}

unsafe extern "C-unwind" fn store_changed(_: NonNull<SCDynamicStore>, _: NonNull<CFArray>, info: *mut c_void) {
    if let Some(signals) = unsafe { info.cast::<Sender<Signal>>().as_ref() } {
        _ = signals.send(Signal::Changed);
    }
}

struct Watch {
    store: CFRetained<SCDynamicStore>,
    _queue: DispatchRetained<DispatchQueue>,
    _signals: Box<Sender<Signal>>,
    client: Retained<CWWiFiClient>,
    _events: Retained<Events>,
}

impl Watch {
    fn start(signals: Sender<Signal>) -> std::result::Result<Self, String> {
        let boxed = Box::new(signals.clone());
        let mut context = SCDynamicStoreContext {
            version: 0,
            info: (&*boxed as *const Sender<Signal>).cast_mut().cast(),
            retain: None,
            release: None,
            copyDescription: None,
        };
        let name = CFString::from_static_str("acde-network-watch");
        let store = unsafe { SCDynamicStore::new(None, &name, Some(store_changed), &mut context) }.ok_or("SCDynamicStoreCreate failed")?;
        let (keys, patterns) = (strings(&WATCH_KEYS), strings(&WATCH_PATTERNS));
        if !unsafe { store.set_notification_keys(Some(keys.as_opaque()), Some(patterns.as_opaque())) } {
            return Err("SCDynamicStoreSetNotificationKeys failed".into());
        }
        let queue = DispatchQueue::new("acde-network-watch", None);
        if !unsafe { store.set_dispatch_queue(Some(&queue)) } {
            return Err("SCDynamicStoreSetDispatchQueue failed".into());
        }
        let client = unsafe { CWWiFiClient::new() };
        let events = Events::new(signals.clone());
        let delegate: &AnyObject = &events;
        unsafe { client.setDelegate(Some(delegate)) };
        let watch = Watch { store, _queue: queue, _signals: boxed, client, _events: events };
        watch.monitor();
        location::subscribe(move || signals.send(Signal::Changed).is_ok());
        Ok(watch)
    }

    fn monitor(&self) {
        for event in WIFI_EVENTS {
            if let Err(e) = unsafe { self.client.startMonitoringEventWithType_error(event) } {
                log::warn!("acde:network: Wi-Fi events ({}): {}", event.0, e.localizedDescription());
            }
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            _ = self.client.stopMonitoringAllEventsAndReturnError();
            self.client.setDelegate(None);
            self.store.set_dispatch_queue(None);
        }
    }
}

#[derive(Clone)]
pub(super) struct Mac;

impl Mac {
    pub(super) fn open() -> Result<Self> {
        Ok(Mac)
    }

    fn state(&self) -> Value {
        assemble(&Snapshot { store: store_values(), services: services(), links: links(), wifi: wifi_now() })
    }

    fn networks(&self, scan_first: bool) -> Result<Value> {
        let Some(interface) = wifi_interface() else { return Ok(json!([])) };
        location::granted()?;
        if !unsafe { interface.powerOn() } {
            return Ok(json!([]));
        }
        let scanned = if scan_first { scan(&interface, None).ok() } else { None };
        let seen = match scanned {
            Some(found) => found.into_iter().map(|(seen, _)| seen).collect(),
            None => unsafe { interface.cachedScanResults() }.map_or_else(Vec::new, |found| found.iter().filter_map(|n| seen_of(&n)).collect()),
        };
        let active = unsafe { interface.ssid() }.map(|ssid| ssid.to_string());
        Ok(listing(seen, active.as_deref(), &saved(&interface)))
    }

    fn join(&self, ssid: &str, password: Option<&str>) -> Result<()> {
        let interface = wifi_interface().ok_or_else(no_wifi)?;
        usable(&interface)?;
        let found = scan(&interface, Some(ssid))?.into_iter().filter(|(seen, _)| seen.ssid == ssid).max_by_key(|(seen, _)| seen.rssi);
        let security = found.as_ref().map(|(seen, _)| seen.security);
        let password = join_password(ssid, security, saved(&interface).iter().any(|s| s == ssid), password)?;
        let Some((seen, network)) = found else { return Err(failure("not_in_range", &format!("{ssid} is not in range"))) };
        associate(&interface, ssid, seen.security, &network, password)
    }

    fn rejoin(&self, interface: &CWInterface) -> Result<()> {
        usable(interface)?;
        let found = scan(interface, None)?;
        let seen: Vec<Seen> = found.iter().map(|(seen, _)| seen.clone()).collect();
        let pick = preferred(&saved(interface), &seen).ok_or_else(|| failure("not_in_range", "no saved Wi-Fi network is in range"))?;
        let (seen, network) = found
            .iter()
            .filter(|(s, _)| s.ssid == pick.ssid)
            .max_by_key(|(s, _)| s.rssi)
            .ok_or_else(|| failure("not_in_range", "no saved Wi-Fi network is in range"))?;
        associate(interface, &seen.ssid, seen.security, network, None)
    }

    fn device(&self, iface: &str, verb: &str) -> Result<Retained<CWInterface>> {
        let interface = wifi_interface();
        let name = interface.as_ref().and_then(|i| unsafe { i.interfaceName() }).map(|n| n.to_string());
        target(iface, name.as_deref(), &services(), verb)?;
        interface.ok_or_else(no_wifi)
    }

    pub(super) fn call(&self, call: NetCall) -> Result<Value> {
        match call {
            NetCall::State => Ok(self.state()),
            NetCall::Networks { scan } => self.networks(scan),
            NetCall::Connect { ssid, password } => self.join(&ssid, password.as_deref()).map(|()| Value::Null),
            NetCall::Activate { iface } => {
                let interface = self.device(&iface, "connect")?;
                self.rejoin(&interface).map(|()| Value::Null)
            }
            NetCall::Disconnect { iface } => {
                let interface = self.device(&iface, "disconnect")?;
                unsafe { interface.disassociate() };
                Ok(Value::Null)
            }
            NetCall::SetWifiEnabled { on } => {
                let interface = wifi_interface().ok_or_else(no_wifi)?;
                unsafe { interface.setPower_error(on) }.map(|()| Value::Null).map_err(|e| failure("network_failed", &e.localizedDescription().to_string()))
            }
            NetCall::RequestLocation => request_location(),
            NetCall::OpenSettings { pane } => open_settings(&pane),
        }
    }

    pub(super) fn start_watching(&self, notify: impl Fn(Value) + Send + 'static) -> Result<()> {
        let (signals, received) = mpsc::channel::<Signal>();
        let (ready, started) = mpsc::channel::<std::result::Result<(), String>>();
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("acde-network-state".into()).spawn(move || {
            let watch = match Watch::start(signals) {
                Ok(watch) => watch,
                Err(e) => {
                    _ = ready.send(Err(e));
                    return;
                }
            };
            _ = ready.send(Ok(()));
            let mut last: Option<Value> = None;
            while let Ok(signal) = received.recv() {
                let mut reconnect = matches!(signal, Signal::Reconnect);
                while let Ok(signal) = received.recv_timeout(SETTLE) {
                    reconnect |= matches!(signal, Signal::Reconnect);
                }
                if reconnect {
                    watch.monitor();
                }
                let state = me.state();
                if last.as_ref() != Some(&state) {
                    last = Some(state.clone());
                    notify(state);
                }
            }
        });
        spawned.map_err(|e| napi::Error::from_reason(e.to_string()))?;
        started.recv().map_err(|e| napi::Error::from_reason(e.to_string()))?.map_err(|e| failure("network_failed", &e))
    }
}

pub(super) fn request_location() -> Result<Value> {
    location::request().map(|now| json!(now.name()))
}

pub(super) fn open_settings(pane: &str) -> Result<Value> {
    let url = settings_url(pane)?;
    let out = std::process::Command::new("/usr/bin/open")
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| failure("network_failed", &format!("open: {e}")))?;
    if out.status.success() {
        Ok(Value::Null)
    } else {
        Err(failure("network_failed", &format!("open {url}: {} {}", out.status, String::from_utf8_lossy(&out.stderr).trim())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reason(error: napi::Error) -> String {
        serde_json::from_str::<Value>(&error.reason).ok().and_then(|v| v["code"].as_str().map(str::to_owned)).unwrap_or(error.reason)
    }

    fn service(iface: &str, name: &str, wifi: bool) -> Service {
        Service { id: format!("id-{iface}"), name: name.into(), iface: iface.into(), wifi, enabled: true }
    }

    fn seen(ssid: &str, rssi: i64, security: Security) -> Seen {
        Seen { ssid: ssid.into(), rssi, security, band: "5GHz" }
    }

    fn home() -> Snapshot {
        let store = json!({
            "State:/Network/Global/IPv4": {"PrimaryInterface": "en0", "Router": "192.168.1.1"},
            "State:/Network/Interface/en0/Link": {"Active": true},
            "State:/Network/Interface/en0/IPv4": {"Addresses": ["192.168.1.89"], "SubnetMasks": ["255.255.255.0"]},
            "State:/Network/Interface/en0/CaptiveNetwork": {"Stage": "Unknown", "WaitingOnUI": false},
            "State:/Network/Interface/en8/Link": {"Active": false},
            "State:/Network/Interface/en8/IPv6": {"Addresses": ["fe80::1"]},
        });
        Snapshot {
            store: store.as_object().cloned().unwrap_or_default(),
            services: vec![service("en7", "USB LAN", false), service("en0", "Wi-Fi", true), service("en8", "iPhone USB", false)],
            links: HashMap::from([("en0".into(), 144_000_000), ("en8".into(), 0)]),
            wifi: Some(Wifi { iface: "en0".into(), power: true, ssid: None, rssi: -58 }),
        }
    }

    #[test]
    fn rssi_reads_as_a_percentage() {
        assert_eq!(strength(-50), 100);
        assert_eq!(strength(-30), 100);
        assert_eq!(strength(-58), 84);
        assert_eq!(strength(-75), 50);
        assert_eq!(strength(-100), 0);
        assert_eq!(strength(-120), 0);
        assert_eq!(strength(0), 0);
    }

    #[test]
    fn a_subnet_mask_becomes_a_prefix() {
        assert_eq!(prefix("255.255.255.0"), Some(24));
        assert_eq!(prefix("255.255.240.0"), Some(20));
        assert_eq!(prefix("nonsense"), None);
    }

    #[test]
    fn device_states_follow_service_power_link_and_address() {
        assert_eq!(device_state(false, Some(true), Some(true), true), "unmanaged");
        assert_eq!(device_state(true, Some(false), Some(true), true), "unavailable");
        assert_eq!(device_state(true, Some(true), Some(true), true), "connected");
        assert_eq!(device_state(true, None, Some(true), false), "connecting");
        assert_eq!(device_state(true, None, Some(false), false), "disconnected");
        assert_eq!(device_state(true, None, None, false), "disconnected");
    }

    #[test]
    fn a_home_wifi_connection_assembles_like_networkmanager_reports_it() {
        let state = assemble(&home());
        assert_eq!(state["wifiEnabled"], true);
        assert_eq!(state["connectivity"], "full");
        assert_eq!(state["primary"], "wifi");
        let devices = state["devices"].as_array().cloned().unwrap_or_default();
        assert_eq!(devices.len(), 2, "the USB adapter that is not plugged in is left out: {devices:?}");
        assert_eq!(devices[0], json!({"iface": "en0", "type": "wifi", "state": "connected", "connection": null, "ip4": "192.168.1.89/24", "strength": 84}));
        assert_eq!(
            devices[1],
            json!({"iface": "en8", "type": "ethernet", "state": "disconnected", "connection": null, "ip4": null, "carrier": false, "speed": 0, "switchable": false})
        );
    }

    #[test]
    fn the_ssid_shows_only_when_core_wlan_gives_it() {
        let mut snapshot = home();
        snapshot.wifi = Some(Wifi { iface: "en0".into(), power: true, ssid: Some("home".into()), rssi: -58 });
        let state = assemble(&snapshot);
        assert_eq!(state["devices"][0]["ssid"], "home");
        assert_eq!(state["devices"][0]["connection"], "home");
        assert!(assemble(&home())["devices"][0].get("ssid").is_none());
    }

    #[test]
    fn wifi_off_is_unavailable_and_nothing_routes_means_no_connectivity() {
        let mut snapshot = home();
        snapshot.wifi = Some(Wifi { iface: "en0".into(), power: false, ssid: None, rssi: 0 });
        snapshot.store.retain(|key, _| !key.contains("en0") && !key.contains("Global"));
        let state = assemble(&snapshot);
        assert_eq!(state["wifiEnabled"], false);
        assert_eq!(state["devices"][0]["state"], "unavailable");
        assert!(state["devices"][0].get("strength").is_none());
        assert_eq!(state["connectivity"], "none");
        assert_eq!(state["primary"], Value::Null);
    }

    #[test]
    fn a_captive_portal_on_the_primary_interface_reads_as_portal() {
        let mut snapshot = home();
        snapshot.store.insert("State:/Network/Interface/en0/CaptiveNetwork".into(), json!({"Stage": "Unknown", "URL": "http://login.example/"}));
        assert_eq!(assemble(&snapshot)["connectivity"], "portal");
        snapshot.store.insert("State:/Network/Interface/en0/CaptiveNetwork".into(), json!({"WaitingOnUI": true}));
        assert_eq!(assemble(&snapshot)["connectivity"], "portal");
    }

    #[test]
    fn an_address_without_a_default_route_is_limited() {
        let mut snapshot = home();
        snapshot.store.remove("State:/Network/Global/IPv4");
        assert_eq!(assemble(&snapshot)["connectivity"], "limited");
    }

    #[test]
    fn a_disabled_service_is_unmanaged_and_a_link_local_address_does_not_connect() {
        let mut snapshot = home();
        snapshot.services[1].enabled = false;
        snapshot.store.insert("State:/Network/Interface/en8/Link".into(), json!({"Active": true}));
        snapshot.store.insert("State:/Network/Interface/en8/IPv4".into(), json!({"Addresses": ["172.20.10.2"], "SubnetMasks": ["255.255.255.240"]}));
        let state = assemble(&snapshot);
        assert_eq!(state["devices"][1]["connection"], "iPhone USB");
        assert_eq!(state["devices"][1]["ip4"], "172.20.10.2/28");
        snapshot.store.remove("State:/Network/Interface/en8/IPv4");
        let state = assemble(&snapshot);
        assert_eq!(state["devices"][0]["state"], "unmanaged");
        assert_eq!(state["devices"][1]["state"], "connecting");
        assert_eq!(state["devices"][1]["carrier"], true);
    }

    #[test]
    fn a_primary_interface_that_is_not_a_listed_device_is_named_by_kind() {
        assert_eq!(primary_kind("utun4", &[]), "vpn");
        assert_eq!(primary_kind("ppp0", &[]), "vpn");
        assert_eq!(primary_kind("bridge100", &[]), "bridge");
        assert_eq!(primary_kind("awdl0", &[]), "other");
        assert_eq!(primary_kind("en8", &[json!({"iface": "en8", "type": "ethernet"})]), "ethernet");
    }

    #[test]
    fn wifi_networks_keep_the_strongest_of_each_name_strongest_first() {
        let found = vec![
            seen("cafe", -80, Security::Open),
            seen("home", -70, Security::Personal),
            seen("home", -50, Security::Personal),
            seen("", -40, Security::Open),
            Seen { ssid: "six".into(), rssi: -60, security: Security::Personal, band: "6GHz" },
        ];
        let listed = listing(found, Some("home"), &["home".into()]);
        assert_eq!(
            listed,
            json!([
                {"ssid": "home", "strength": 100, "secure": true, "band": "5GHz", "active": true, "saved": true},
                {"ssid": "six", "strength": 80, "secure": true, "band": "6GHz", "active": false, "saved": false},
                {"ssid": "cafe", "strength": 40, "secure": false, "band": "5GHz", "active": false, "saved": false},
            ])
        );
    }

    #[test]
    fn security_reads_open_personal_and_enterprise() {
        assert_eq!(Security::of(&[CWSecurity::None]), Security::Open);
        assert_eq!(Security::of(&[CWSecurity::OWE]), Security::Open);
        assert_eq!(Security::of(&[CWSecurity::WPA2Personal, CWSecurity::WPA3Personal]), Security::Personal);
        assert_eq!(Security::of(&[CWSecurity::WPA2Enterprise]), Security::Enterprise);
        assert_eq!(Security::of(&[CWSecurity::WPA2Enterprise, CWSecurity::WPA2Personal]), Security::Personal);
        assert_eq!(Security::of(&[]), Security::Personal);
        assert_eq!(band(CWChannelBand::Band2GHz), "2.4GHz");
        assert_eq!(band(CWChannelBand::Band5GHz), "5GHz");
        assert_eq!(band(CWChannelBand::Band6GHz), "6GHz");
    }

    #[test]
    fn joining_decides_the_password_or_the_reason_before_touching_the_radio() {
        assert_eq!(reason(join_password("x", None, false, Some("pw")).unwrap_err()), "not_in_range");
        assert_eq!(reason(join_password("x", Some(Security::Enterprise), true, Some("pw")).unwrap_err()), "unsupported");
        assert_eq!(reason(join_password("x", Some(Security::Personal), false, None).unwrap_err()), "password_required");
        assert_eq!(join_password("x", Some(Security::Personal), true, None).ok(), Some(None));
        assert_eq!(join_password("x", Some(Security::Personal), false, Some("pw")).ok(), Some(Some("pw")));
        assert_eq!(join_password("x", Some(Security::Open), false, Some("pw")).ok(), Some(None));
        assert_eq!(reason(join_failed("x", Security::Personal, None, "no key")), "password_required");
        assert_eq!(reason(join_failed("x", Security::Personal, Some("pw"), "bad")), "network_failed");
        assert_eq!(reason(join_failed("x", Security::Open, None, "bad")), "network_failed");
    }

    #[test]
    fn activating_wifi_joins_the_first_saved_network_in_range() {
        let found = vec![seen("cafe", -40, Security::Open), seen("work", -70, Security::Personal), seen("home", -60, Security::Personal)];
        assert_eq!(preferred(&["home".into(), "work".into()], &found).map(|n| n.ssid.as_str()), Some("home"));
        assert_eq!(preferred(&["gone".into(), "work".into()], &found).map(|n| n.ssid.as_str()), Some("work"));
        assert!(preferred(&["gone".into()], &found).is_none());
    }

    #[test]
    fn only_wifi_can_be_switched_and_wired_points_at_system_settings() {
        let services = [service("en0", "Wi-Fi", true), service("en8", "iPhone USB", false)];
        assert_eq!(target("en0", Some("en0"), &services, "disconnect").ok(), Some(Target::Wifi));
        assert_eq!(reason(target("en8", Some("en0"), &services, "disconnect").unwrap_err()), "unsupported");
        assert_eq!(reason(target("en9", Some("en0"), &services, "connect").unwrap_err()), "no_device");
        assert_eq!(reason(target("en0", None, &services[1..], "connect").unwrap_err()), "no_device");
    }

    #[test]
    fn settings_panes_map_to_system_settings_links() {
        assert_eq!(settings_url("network").ok(), Some("x-apple.systempreferences:com.apple.Network-Settings.extension"));
        assert_eq!(settings_url("wifi").ok(), Some("x-apple.systempreferences:com.apple.wifi-settings-extension"));
        assert_eq!(settings_url("location").ok(), Some("x-apple.systempreferences:com.apple.preference.security?Privacy_LocationServices"));
        assert_eq!(reason(settings_url("bluetooth").unwrap_err()), "bad_request");
    }

    fn redacted(mut state: Value) -> Value {
        for device in state["devices"].as_array_mut().into_iter().flatten() {
            for field in ["ssid", "connection"] {
                if let Some(text) = device[field].as_str().filter(|_| device["type"] == "wifi") {
                    device[field] = json!(format!("{}…", text.chars().take(2).collect::<String>()));
                }
            }
        }
        state
    }

    #[test]
    fn this_machine_reads_its_network_without_changing_anything() {
        let mac = Mac::open().unwrap_or(Mac);
        let state = mac.call(NetCall::State).unwrap_or_else(|e| panic!("state: {}", e.reason));
        eprintln!("state: {}", redacted(state.clone()));
        assert!(state["wifiEnabled"].is_boolean());
        assert!(["full", "limited", "portal", "none", "unknown"].contains(&state["connectivity"].as_str().unwrap_or("")));
        let devices = state["devices"].as_array().cloned().unwrap_or_default();
        for device in &devices {
            assert!(device["iface"].is_string() && device["state"].is_string(), "{device}");
            assert!(device["type"] == "wifi" || device["type"] == "ethernet", "{device}");
        }
        if let Some(wifi) = wifi_now() {
            assert!(devices.iter().any(|d| d["iface"] == wifi.iface.as_str()), "the Wi-Fi interface {} is listed", wifi.iface);
        }
        let authorization = location::status().unwrap_or_else(|e| panic!("location: {}", e.reason));
        eprintln!("location: {}", authorization.name());
        let networks = mac.call(NetCall::Networks { scan: false });
        if authorization != location::Authorization::Granted {
            assert!(devices.iter().all(|d| d.get("ssid").is_none()), "no Wi-Fi name without Location");
            if wifi_now().is_some() {
                assert_eq!(networks.err().map(reason).as_deref(), Some("location_required"));
            }
        } else {
            eprintln!("networks: {}", networks.map(|n| n.as_array().map_or(0, Vec::len)).unwrap_or(0));
        }
    }

    #[test]
    fn this_machine_starts_watching_without_changing_anything() {
        let watched = Mac.start_watching(|_| {});
        assert!(watched.is_ok(), "{:?}", watched.err().map(|e| e.reason));
    }
}
