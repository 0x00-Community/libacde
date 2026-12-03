use std::ffi::{CStr, CString, c_char, c_void};
use std::fs;
use std::io::Read;
use std::mem::{MaybeUninit, size_of};
use std::path::{Path, PathBuf};
use std::ptr::{NonNull, null, null_mut};
use std::sync::atomic::{AtomicU64, Ordering};

use objc2::msg_send;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_core_foundation::{CFRetained, CFString};
use objc2_foundation::{NSArray, NSData, NSError, NSString, NSTimeZone};
use serde_json::{Value, json};

use super::super::iokit;
use super::{SKIP_GIB, linked_zone};

#[link(name = "SystemConfiguration", kind = "framework")]
unsafe extern "C" {
    fn SCDynamicStoreCopyComputerName(store: *const c_void, encoding: *mut u32) -> *mut CFString;
}

#[link(name = "OpenDirectory", kind = "framework")]
unsafe extern "C" {
    static kODRecordTypeUsers: &'static NSString;
    static kODAttributeTypePicture: &'static NSString;
    static kODAttributeTypeJPEGPhoto: &'static NSString;
}

const NODE_AUTHENTICATION: u32 = 0x2201;

fn sysctl_text(name: &CStr) -> Option<String> {
    let mut size = 0usize;
    if unsafe { libc::sysctlbyname(name.as_ptr(), null_mut(), &mut size, null_mut(), 0) } != 0 || size == 0 {
        return None;
    }
    let mut bytes = vec![0u8; size];
    if unsafe { libc::sysctlbyname(name.as_ptr(), bytes.as_mut_ptr().cast(), &mut size, null_mut(), 0) } != 0 {
        return None;
    }
    bytes.truncate(size);
    let text = CStr::from_bytes_until_nul(&bytes).map_or_else(|_| String::from_utf8_lossy(&bytes).into_owned(), |c| c.to_string_lossy().into_owned());
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

fn sysctl_value<T: Copy>(name: &CStr) -> Option<T> {
    let mut value = MaybeUninit::<T>::uninit();
    let mut size = size_of::<T>();
    let ok = unsafe { libc::sysctlbyname(name.as_ptr(), value.as_mut_ptr().cast(), &mut size, null_mut(), 0) } == 0;
    (ok && size == size_of::<T>()).then(|| unsafe { value.assume_init() })
}

fn computer_name() -> Option<String> {
    let raw = NonNull::new(unsafe { SCDynamicStoreCopyComputerName(null(), null_mut()) })?;
    let name: CFRetained<CFString> = unsafe { CFRetained::from_raw(raw) };
    let name = name.to_string().trim().to_owned();
    (!name.is_empty()).then_some(name)
}

fn host_name(kernel: &str) -> String {
    kernel.strip_suffix(".local").unwrap_or(kernel).to_owned()
}

fn uptime() -> u64 {
    let Some(boot) = sysctl_value::<libc::timeval>(c"kern.boottime") else { return 0 };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    now.saturating_sub(u64::try_from(boot.tv_sec).unwrap_or(0))
}

fn gpus() -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    iokit::each_service(c"IOAccelerator", |properties| {
        if let Some(model) = iokit::text(properties, "model").map(|m| m.trim().to_owned()).filter(|m| !m.is_empty())
            && !names.contains(&model)
        {
            names.push(model);
        }
    });
    names
}

fn has_service(class: &CStr) -> bool {
    let mut found = false;
    iokit::each_service(class, |_| found = true);
    found
}

fn serial() -> Option<String> {
    let mut serial = None;
    iokit::each_service(c"IOPlatformExpertDevice", |properties| {
        serial = serial.take().or_else(|| iokit::text(properties, "IOPlatformSerialNumber").filter(|s| !s.trim().is_empty()));
    });
    serial
}

pub(super) fn info() -> Value {
    let kernel_host = sysctl_text(c"kern.hostname").unwrap_or_default();
    let version = sysctl_text(c"kern.osproductversion");
    let cores = sysctl_value::<i32>(c"hw.logicalcpu").and_then(|n| usize::try_from(n).ok()).filter(|n| *n > 0);
    let cores = cores.unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0));
    json!({
        "hostname": computer_name().unwrap_or_else(|| host_name(&kernel_host)),
        "os": version.map_or_else(|| "macOS".to_owned(), |v| format!("macOS {v}")),
        "kernel": sysctl_text(c"kern.osrelease").unwrap_or_default(),
        "cpu": sysctl_text(c"machdep.cpu.brand_string").unwrap_or_default(),
        "cores": cores,
        "memory": sysctl_value::<u64>(c"hw.memsize").unwrap_or(0),
        "gpu": gpus(),
        "npu": has_service(c"H11ANEIn").then_some("Apple Neural Engine"),
        "uptimeSeconds": uptime(),
        "serial": serial(),
    })
}

fn c_text(raw: &[c_char]) -> String {
    let bytes: Vec<u8> = raw.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn shown(path: &str, fstype: &str, flags: u32) -> bool {
    let flags = flags as i32;
    flags & libc::MNT_LOCAL != 0 && flags & libc::MNT_DONTBROWSE == 0 && !path.starts_with("/System/Volumes/") && !matches!(fstype, "devfs" | "autofs")
}

fn mounted() -> Vec<String> {
    let count = unsafe { libc::getfsstat(null_mut(), 0, libc::MNT_NOWAIT) };
    let Ok(count) = usize::try_from(count) else { return Vec::new() };
    let mut all: Vec<libc::statfs> = Vec::with_capacity(count + 8);
    let bytes = all.capacity() * size_of::<libc::statfs>();
    let got = unsafe { libc::getfsstat(all.as_mut_ptr(), i32::try_from(bytes).unwrap_or(i32::MAX), libc::MNT_NOWAIT) };
    let Ok(got) = usize::try_from(got) else { return Vec::new() };
    unsafe { all.set_len(got.min(all.capacity())) };
    let mut paths: Vec<String> =
        all.iter().filter(|stat| shown(&c_text(&stat.f_mntonname), &c_text(&stat.f_fstypename), stat.f_flags)).map(|stat| c_text(&stat.f_mntonname)).collect();
    paths.sort_by(|a, b| (a.as_str() != "/", a.as_str()).cmp(&(b.as_str() != "/", b.as_str())));
    paths.dedup();
    paths
}

#[repr(C)]
struct VolumeName {
    length: u32,
    name: libc::attrreference_t,
    bytes: [u8; 1024],
}

fn volume_name(path: &str) -> Option<String> {
    let path = CString::new(path).ok()?;
    let mut list = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: 0,
        volattr: libc::ATTR_VOL_INFO | libc::ATTR_VOL_NAME,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    let mut answer = MaybeUninit::<VolumeName>::zeroed();
    let asked = unsafe { libc::getattrlist(path.as_ptr(), (&raw mut list).cast(), answer.as_mut_ptr().cast(), size_of::<VolumeName>(), libc::FSOPT_NOFOLLOW) };
    if asked != 0 {
        return None;
    }
    let answer = unsafe { answer.assume_init() };
    let whole = unsafe { std::slice::from_raw_parts((&raw const answer).cast::<u8>(), size_of::<VolumeName>()) };
    attribute_text(whole, size_of::<u32>())
}

fn attribute_text(buffer: &[u8], at: usize) -> Option<String> {
    let field = |from: usize| -> Option<[u8; 4]> { buffer.get(from..from + 4)?.try_into().ok() };
    let length = (u32::from_ne_bytes(field(0)?) as usize).min(buffer.len());
    let offset = i32::from_ne_bytes(field(at)?);
    let size = u32::from_ne_bytes(field(at + 4)?) as usize;
    let start = at.checked_add_signed(offset as isize)?;
    let bytes = buffer.get(start..start.checked_add(size)?.min(length))?;
    let text = CStr::from_bytes_until_nul(bytes).map_or_else(|_| String::from_utf8_lossy(bytes).into_owned(), |c| c.to_string_lossy().into_owned());
    (!text.is_empty()).then_some(text)
}

pub(super) fn storage() -> Value {
    let volumes: Vec<Value> = mounted()
        .into_iter()
        .filter_map(|path| {
            let stat = rustix::fs::statfs(path.as_str()).ok()?;
            let block = u64::from(stat.f_bsize);
            let size = stat.f_blocks.saturating_mul(block);
            let free = stat.f_bavail.saturating_mul(block);
            (size >= SKIP_GIB).then(|| {
                let label = volume_name(&path).unwrap_or_default();
                json!({ "path": path, "label": label, "size": size, "free": free })
            })
        })
        .collect();
    Value::Array(volumes)
}

fn server_of(conf: &str) -> Option<String> {
    conf.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        (words.next()? == "server").then(|| words.next().map(str::to_owned)).flatten()
    })
}

fn system_zone() -> String {
    autoreleasepool(|_| NSTimeZone::systemTimeZone().name().to_string())
}

pub(super) fn time() -> Value {
    let server = fs::read_to_string("/etc/ntp.conf").ok().as_deref().and_then(server_of);
    json!({
        "canSetTime": false,
        "timezone": linked_zone().unwrap_or_else(system_zone),
        "ntp": false,
        "canNtp": false,
        "synchronized": false,
        "lastSync": null,
        "server": server,
    })
}

pub(super) fn timezones() -> Result<Value, String> {
    let mut zones: Vec<String> = autoreleasepool(|_| NSTimeZone::knownTimeZoneNames().iter().map(|zone| zone.to_string()).collect());
    zones.sort();
    Ok(json!(zones))
}

fn refused(message: &str) -> Result<Value, String> {
    Err(json!({ "code": "unsupported", "message": message }).to_string())
}

pub(super) fn set_timezone(_zone: &str) -> Result<Value, String> {
    refused("the time zone is changed in macOS System Settings")
}

pub(super) fn set_ntp(_on: bool) -> Result<Value, String> {
    refused("automatic time is changed in macOS System Settings")
}

pub(super) fn set_time(_epoch_ms: f64) -> Result<Value, String> {
    refused("the date and time are changed in macOS System Settings")
}

pub(super) fn sync_now() -> Result<Value, String> {
    refused("macOS syncs the time itself; automatic time is changed in macOS System Settings")
}

pub(super) fn set_hostname(_name: &str) -> Result<Value, String> {
    refused("the computer name is changed in macOS System Settings")
}

fn passwd(uid: u32) -> Option<(String, String)> {
    let mut buffer = vec![0 as c_char; 4096];
    let mut entry = MaybeUninit::<libc::passwd>::zeroed();
    let mut found: *mut libc::passwd = null_mut();
    let ok = unsafe { libc::getpwuid_r(uid, entry.as_mut_ptr(), buffer.as_mut_ptr(), buffer.len(), &mut found) } == 0;
    if !ok || found.is_null() {
        return None;
    }
    let text = |raw: *const c_char| if raw.is_null() { String::new() } else { unsafe { CStr::from_ptr(raw) }.to_string_lossy().into_owned() };
    let entry = unsafe { &*found };
    let gecos = text(entry.pw_gecos);
    Some((text(entry.pw_name), gecos.split(',').next().unwrap_or("").to_owned()))
}

struct Pictures {
    picture: Option<String>,
    photo: Option<Vec<u8>>,
}

fn directory_record(user: &str) -> Option<Retained<AnyObject>> {
    let (sessions, nodes) = (AnyClass::get(c"ODSession")?, AnyClass::get(c"ODNode")?);
    let session: Option<Retained<AnyObject>> = unsafe { msg_send![sessions, defaultSession] };
    let session = session?;
    let node: Result<Retained<AnyObject>, Retained<NSError>> = unsafe { msg_send![nodes, nodeWithSession: &*session, type: NODE_AUTHENTICATION, error: _] };
    let attributes = unsafe { NSArray::from_slice(&[kODAttributeTypePicture, kODAttributeTypeJPEGPhoto]) };
    let name = NSString::from_str(user);
    let record: Result<Retained<AnyObject>, Retained<NSError>> =
        unsafe { msg_send![&*node.ok()?, recordWithRecordType: kODRecordTypeUsers, name: &*name, attributes: &*attributes, error: _] };
    record.ok()
}

fn first_value(record: &AnyObject, attribute: &NSString) -> Option<Retained<AnyObject>> {
    let values: Result<Retained<NSArray<AnyObject>>, Retained<NSError>> = unsafe { msg_send![record, valuesForAttribute: attribute, error: _] };
    values.ok()?.firstObject()
}

fn pictures(user: &str) -> Pictures {
    autoreleasepool(|_| {
        let Some(record) = directory_record(user) else {
            return Pictures { picture: None, photo: None };
        };
        let picture = first_value(&record, unsafe { kODAttributeTypePicture }).and_then(|v| v.downcast::<NSString>().ok()).map(|s| s.to_string());
        let photo = first_value(&record, unsafe { kODAttributeTypeJPEGPhoto }).and_then(|v| v.downcast::<NSData>().ok()).map(|d| d.to_vec());
        Pictures { picture, photo }
    })
}

fn image_kind(head: &[u8]) -> Option<&'static str> {
    if head.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if head.starts_with(&[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n']) {
        Some("png")
    } else {
        None
    }
}

fn shows(path: &Path) -> bool {
    let mut head = [0u8; 8];
    fs::File::open(path).and_then(|mut file| file.read_exact(&mut head)).is_ok() && image_kind(&head).is_some()
}

fn cache_dir() -> Option<PathBuf> {
    let absolute = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    Some(absolute("XDG_CACHE_HOME").or_else(|| Some(absolute("HOME")?.join(".cache")))?.join("acde").join("user"))
}

fn kept(photo: &[u8], dir: &Path) -> Option<PathBuf> {
    let path = dir.join(format!("avatar.{}", image_kind(photo)?));
    if fs::read(&path).is_ok_and(|old| old == photo) {
        return Some(path);
    }
    static WRITES: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(dir).ok()?;
    let fresh = dir.join(format!(".avatar.{}.{}", std::process::id(), WRITES.fetch_add(1, Ordering::Relaxed)));
    let moved = fs::write(&fresh, photo).and_then(|()| fs::rename(&fresh, &path));
    if moved.is_err() {
        let _ = fs::remove_file(&fresh);
    }
    (moved.is_ok() || fs::read(&path).is_ok_and(|now| now == photo)).then_some(path)
}

fn avatar(found: Pictures, dir: Option<&Path>) -> Option<String> {
    if let Some(picture) = found.picture.filter(|p| shows(Path::new(p))) {
        return Some(picture);
    }
    kept(&found.photo?, dir?).map(|path| path.to_string_lossy().into_owned())
}

pub(super) fn user() -> Value {
    let uid = rustix::process::getuid().as_raw();
    let (name, full) = passwd(uid).unwrap_or_else(|| (std::env::var("USER").unwrap_or_default(), String::new()));
    let avatar = if name.is_empty() { None } else { avatar(pictures(&name), cache_dir().as_deref()) };
    let full = if full.is_empty() { name.clone() } else { full };
    json!({ "name": name, "fullName": full, "avatar": avatar })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_machine() {
        let info = info();
        println!("info {info}");
        assert!(!info["hostname"].as_str().unwrap_or("").is_empty());
        assert!(info["os"].as_str().is_some_and(|os| os.starts_with("macOS ")));
        assert!(!info["kernel"].as_str().unwrap_or("").is_empty());
        assert!(!info["cpu"].as_str().unwrap_or("").is_empty());
        assert_eq!(info["cores"].as_u64(), std::thread::available_parallelism().ok().map(|n| n.get() as u64));
        assert!(info["memory"].as_u64().unwrap_or(0) >= SKIP_GIB);
        assert!(info["uptimeSeconds"].as_u64().unwrap_or(0) > 0);
        assert_eq!(info["gpu"], json!(gpus()));
        assert!(info["gpu"].as_array().unwrap().iter().all(|gpu| gpu.as_str().is_some_and(|name| !name.is_empty())));
        assert_eq!(info["npu"], json!(has_service(c"H11ANEIn").then_some("Apple Neural Engine")));
        let volumes = storage();
        println!("storage {volumes}");
        let volumes = volumes.as_array().cloned().unwrap_or_default();
        assert_eq!(volumes.first().map(|v| &v["path"]), Some(&json!("/")));
        assert!(!volumes[0]["label"].as_str().unwrap_or("").is_empty());
        assert!(volumes.iter().all(|v| v["size"].as_u64() >= v["free"].as_u64()));
        assert!(volumes.iter().all(|v| !v["path"].as_str().unwrap_or("").starts_with("/System/Volumes/")));
        let time = time();
        println!("time {time}");
        let zones = timezones().unwrap_or_default();
        let zones = zones.as_array().cloned().unwrap_or_default();
        println!("timezones {} first {:?} last {:?}", zones.len(), zones.first(), zones.last());
        assert!(time["timezone"].as_str().is_some_and(|name| jiff::tz::TimeZone::get(name).is_ok()));
        assert!(zones.contains(&json!("Europe/Paris")));
        assert!(zones.windows(2).all(|pair| pair[0].as_str() < pair[1].as_str()));
        let user = user();
        println!("user {user}");
        assert_eq!(user["name"].as_str(), passwd(rustix::process::getuid().as_raw()).map(|(name, _)| name).as_deref());
        assert!(user["avatar"].as_str().is_none_or(|path| shows(Path::new(path))));
    }

    #[test]
    fn changes_are_refused_as_unsupported() {
        let answers = [set_timezone("Europe/Paris"), set_ntp(true), set_time(0.0), sync_now(), set_hostname("mac")];
        for answer in answers {
            let error: Value = serde_json::from_str(&answer.expect_err("macOS changes these in System Settings")).unwrap_or_default();
            println!("{error}");
            assert_eq!(error["code"], "unsupported");
            assert!(error["message"].as_str().is_some_and(|m| m.contains("macOS")));
        }
    }

    #[test]
    fn only_local_browsable_volumes_are_listed() {
        let local = libc::MNT_LOCAL as u32;
        assert!(shown("/", "apfs", local | libc::MNT_RDONLY as u32));
        assert!(shown("/Volumes/Data", "hfs", local));
        assert!(!shown("/System/Volumes/Data", "apfs", local));
        assert!(!shown("/Library/Developer/CoreSimulator/Volumes/iOS", "apfs", local | libc::MNT_DONTBROWSE as u32));
        assert!(!shown("/dev", "devfs", local));
        assert!(!shown("/Users/a/OrbStack", "nfs", 0));
    }

    #[test]
    fn the_volume_name_is_read_from_its_attribute_reference() {
        let mut buffer = Vec::new();
        buffer.extend_from_slice(&25u32.to_ne_bytes());
        buffer.extend_from_slice(&8i32.to_ne_bytes());
        buffer.extend_from_slice(&13u32.to_ne_bytes());
        buffer.extend_from_slice(b"Macintosh HD\0");
        buffer.extend_from_slice(&[0; 16]);
        assert_eq!(attribute_text(&buffer, 4).as_deref(), Some("Macintosh HD"));
        assert_eq!(attribute_text(&buffer[..8], 4), None);
        let mut outside = buffer.clone();
        outside[4..8].copy_from_slice(&400i32.to_ne_bytes());
        assert_eq!(attribute_text(&outside, 4), None);
    }

    #[test]
    fn small_readers() {
        assert_eq!(server_of("# comment\nserver time.apple.com\nserver other\n").as_deref(), Some("time.apple.com"));
        assert_eq!(server_of("pool x\n"), None);
        assert_eq!(host_name("my-mac.local"), "my-mac");
        assert_eq!(super::super::zone_of("/var/db/timezone/zoneinfo/Asia/Singapore").as_deref(), Some("Asia/Singapore"));
        assert_eq!(image_kind(&[0xff, 0xd8, 0xff, 0xe0]), Some("jpg"));
        assert_eq!(image_kind(b"\0\0\0\x18ftypheic"), None);
    }

    #[test]
    fn an_account_without_a_record_or_a_value_has_no_pictures() {
        let missing = pictures("acde-no-such-user-7f3a");
        assert_eq!((missing.picture, missing.photo), (None, None));
        let name = passwd(rustix::process::getuid().as_raw()).map(|(name, _)| name).unwrap_or_default();
        let made_up = NSString::from_str("dsAttrTypeNative:acde-no-such-attribute");
        let found = autoreleasepool(|_| directory_record(&name).map(|record| first_value(&record, &made_up).is_some()));
        assert_eq!(found, Some(false));
    }

    #[test]
    fn concurrent_first_reads_all_get_the_avatar() {
        let dir = std::env::temp_dir().join(format!("acde-avatar-race-{}", std::process::id()));
        let jpeg = [0xff, 0xd8, 0xff, 0xe1, 9, 8, 7];
        let paths: Vec<Option<PathBuf>> = std::thread::scope(|s| {
            let readers: Vec<_> = (0..8).map(|_| s.spawn(|| kept(&jpeg, &dir))).collect();
            readers.into_iter().map(|reader| reader.join().ok().flatten()).collect()
        });
        assert!(paths.iter().all(|path| path.as_deref() == Some(dir.join("avatar.jpg").as_path())));
        assert_eq!(fs::read_dir(&dir).map(|entries| entries.count()).ok(), Some(1));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_avatar_is_a_picture_the_page_can_show() {
        let dir = std::env::temp_dir().join(format!("acde-avatar-{}", std::process::id()));
        let jpeg = [0xff, 0xd8, 0xff, 0xe0, 1, 2, 3, 4];
        let heic = Pictures { picture: Some("/nonexistent/Dandelion.heic".into()), photo: Some(jpeg.to_vec()) };
        let written = avatar(heic, Some(&dir)).expect("the photo is written");
        assert_eq!(Path::new(&written), dir.join("avatar.jpg"));
        assert_eq!(fs::read(&written).ok().as_deref(), Some(&jpeg[..]));
        let again = Pictures { picture: None, photo: Some(jpeg.to_vec()) };
        assert_eq!(avatar(again, Some(&dir)), Some(written.clone()));
        let picture = Pictures { picture: Some(written.clone()), photo: None };
        assert_eq!(avatar(picture, None), Some(written));
        assert_eq!(avatar(Pictures { picture: None, photo: Some(b"heic".to_vec()) }, Some(&dir)), None);
        assert_eq!(avatar(Pictures { picture: None, photo: None }, Some(&dir)), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
