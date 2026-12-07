use crate::runtime::failure::{Failure, Outcome};
use crate::runtime::fs::beneath::{self, Dir, OpenOptions};
use crate::runtime::fs::ranged::{self, MAX_CHUNK, PART, Range, RangeOptions};
use crate::runtime::fs::save;
use crate::runtime::fs::workspace::{Contents, ModifiedMs};
use crate::runtime::sync::Locked;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const BUFFER: usize = 1024 * 1024;
const UNWRITTEN: &str = "0-unwritten";

#[derive(Clone, Debug)]
pub struct LentFile {
    pub name: String,
    pub label: String,
    pub writable: bool,
    held: Arc<Held>,
}

#[derive(Debug)]
struct Held {
    file: Mutex<Option<Arc<File>>>,
    installing: Mutex<()>,
    picked_ms: i64,
    place: Option<Place>,
    asks: bool,
    granted: AtomicBool,
    staged: Mutex<Option<File>>,
}

#[derive(Debug)]
struct Place {
    dir: Dir,
    name: String,
    folder: String,
}

pub(crate) struct Draft {
    pub(crate) file: File,
    pub(crate) temp: String,
}

impl LentFile {
    fn held(name: String, label: String, writable: bool, file: Option<File>, place: Option<Place>, asks: bool) -> Self {
        let held = Held {
            file: Mutex::new(file.map(Arc::new)),
            installing: Mutex::new(()),
            picked_ms: now_ms(),
            place,
            asks,
            granted: AtomicBool::new(false),
            staged: Mutex::new(None),
        };
        Self { name, label, writable, held: Arc::new(held) }
    }

    #[cfg(unix)]
    pub fn from_fd(name: String, label: String, writable: bool, fd: std::os::fd::OwnedFd) -> Self {
        Self::held(name, label, writable, Some(File::from(fd)), None, false)
    }

    pub fn open(path: &str, writable: bool) -> io::Result<Self> {
        let file = std::fs::OpenOptions::new().read(true).write(writable).open(path)?;
        Self::opened(path, file, writable, false)
    }

    pub fn open_to_save(path: &str) -> io::Result<Self> {
        match std::fs::OpenOptions::new().read(true).write(true).open(path) {
            Ok(file) => Self::opened(path, file, true, false),
            Err(error) if error.kind() == io::ErrorKind::NotFound => match std::fs::symlink_metadata(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    let place = Place::vacant(path).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "its folder does not open"))?;
                    match place.dir.symlink_metadata(&place.name) {
                        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::held(String::new(), label_of(path), true, None, Some(place), false)),
                        Err(error) => Err(error),
                        Ok(_) => Err(io::Error::new(io::ErrorKind::AlreadyExists, "the name was taken while it was being chosen")),
                    }
                }
                Err(error) => Err(error),
                Ok(_) => Err(error),
            },
            Err(error) => Err(error),
        }
    }

    pub fn open_asking(path: &str) -> io::Result<Self> {
        match std::fs::OpenOptions::new().read(true).write(true).open(path) {
            Ok(file) => Self::opened(path, file, false, true),
            Err(_) => Self::open(path, false),
        }
    }

    fn opened(path: &str, file: File, writable: bool, asks: bool) -> io::Result<Self> {
        if !file.metadata()?.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a regular file"));
        }
        Ok(Self::held(String::new(), label_of(path), writable, Some(file), Place::of(path), asks))
    }

    pub(crate) fn named(self, name: String) -> Self {
        Self { name, ..self }
    }

    pub(crate) fn checked(self) -> Outcome<Self> {
        if self.name.is_empty() {
            return Err(Failure::invalid("a lent file has a name"));
        }
        let label = if self.label.is_empty() { self.name.clone() } else { self.label };
        Ok(Self { label, ..self })
    }

    pub(crate) fn file(&self) -> io::Result<Arc<File>> {
        self.current().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("nothing has been written to {} yet", self.label)))
    }

    fn current(&self) -> Option<Arc<File>> {
        self.held.file.locked().clone()
    }

    pub(crate) fn unwritten(&self) -> bool {
        self.held.file.locked().is_none()
    }

    pub(crate) fn same(&self, other: &LentFile) -> bool {
        Arc::ptr_eq(&self.held, &other.held)
    }

    pub fn asks(&self) -> bool {
        self.held.asks && !self.may_write()
    }

    pub fn may_write(&self) -> bool {
        self.writable || self.held.granted.load(Ordering::Relaxed)
    }

    pub fn grant(&self) -> bool {
        if self.held.asks {
            self.held.granted.store(true, Ordering::Relaxed);
        }
        self.may_write()
    }

    pub fn stage(&self, draft: File) {
        *self.held.staged.locked() = Some(draft);
    }

    pub fn reopened(&self, file: File) {
        *self.held.staged.locked() = None;
        *self.held.file.locked() = Some(Arc::new(file));
    }

    fn staged(&self) -> Option<File> {
        self.held.staged.locked().take()
    }

    pub fn folder(&self) -> Option<String> {
        self.held.place.as_ref().map(|place| place.folder.clone())
    }

    pub(crate) fn identity(&self) -> io::Result<(u64, u64)> {
        save::identity(&*self.file()?)
    }

    pub(crate) fn modified_ms(&self) -> io::Result<i64> {
        match self.current() {
            Some(file) => Ok(file.metadata()?.modified_ms()),
            None => Ok(self.held.picked_ms),
        }
    }

    pub(crate) fn writable(&self) -> Outcome<()> {
        match self.may_write() {
            true => Ok(()),
            false => Err(Failure::http(403, format!("{} was picked read-only", self.label))),
        }
    }

    pub(crate) fn read(&self) -> Outcome<Contents> {
        let Some(file) = self.current() else {
            return Ok(Contents { data: Vec::new(), modified_ms: self.held.picked_ms, version: UNWRITTEN.to_owned() });
        };
        let info = file.metadata()?;
        let version = save::version(&file)?;
        Ok(Contents { data: span(&file, 0, info.len())?, modified_ms: info.modified_ms(), version })
    }

    pub(crate) fn write(&self, data: &[u8]) -> Outcome<()> {
        self.writable()?;
        if let Some(staged) = self.staged() {
            write_all_at(&staged, data, 0)?;
            staged.set_len(data.len() as u64)?;
            return Ok(staged.sync_all()?);
        }
        match self.draft()? {
            Some(mut draft) => match draft.file.write_all(data) {
                Ok(()) => self.commit(draft),
                Err(error) => {
                    self.discard(draft);
                    Err(error.into())
                }
            },
            None => {
                let _installing = self.held.installing.locked();
                let file = self.target()?;
                write_all_at(&file, data, 0)?;
                file.set_len(data.len() as u64)?;
                Ok(file.sync_data()?)
            }
        }
    }

    pub(crate) fn read_range(&self, offset: Option<u64>, length: Option<u64>, options: &RangeOptions) -> Outcome<Range> {
        let (Some(offset), Some(length)) = (offset, length) else {
            return Err(Failure::invalid("offset and length are non-negative integers"));
        };
        if length > MAX_CHUNK {
            return Err(Failure::http(413, "a range is at most 16 MiB"));
        }
        let file = self.current();
        let version = match &file {
            Some(file) => save::version(file)?,
            None => UNWRITTEN.to_owned(),
        };
        if options.if_version.as_ref().is_some_and(|expected| *expected != version) {
            return Err(Failure::conflict("file changed since it was opened; open it again"));
        }
        let Some(file) = file else {
            return Ok(Range { data: Vec::new(), offset: 0, size: 0, modified_ms: self.held.picked_ms, version });
        };
        let info = file.metadata()?;
        let size = info.len();
        let offset = offset.min(size);
        let data = span(&file, offset, length.min(size - offset))?;
        Ok(Range { data, offset, size, modified_ms: info.modified_ms(), version })
    }

    pub(crate) fn still_there(&self) -> Outcome<()> {
        let Some(place) = &self.held.place else { return Ok(()) };
        if self.unwritten() {
            return self.still_free(place);
        }
        let lent = self.identity()?;
        match beneath::read(&place.dir, &place.name, true) {
            Ok(found) if save::identity(&found)? == lent => Ok(()),
            Ok(_) => Err(Failure::conflict(format!("{} was replaced by another file after it was opened; nothing was written", self.label))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                Err(Failure::http(404, format!("{} was moved or deleted after it was opened; nothing was written", self.label)))
            }
            Err(error) => Err(error.into()),
        }
    }

    fn still_free(&self, place: &Place) -> Outcome<()> {
        match place.dir.symlink_metadata(&place.name) {
            Ok(_) => Err(self.taken()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    fn taken(&self) -> Failure {
        Failure::conflict(format!("{} was made by another program after it was chosen; nothing was written", self.label))
    }

    fn target(&self) -> Outcome<Arc<File>> {
        self.current().ok_or_else(|| {
            Failure::http(403, format!("{} cannot be made in one step: its folder refuses the draft a new file is written to; nothing was written", self.label))
        })
    }

    pub(crate) fn draft(&self) -> Outcome<Option<Draft>> {
        let Some(place) = &self.held.place else { return Ok(None) };
        self.still_there()?;
        ranged::sweep(&place.dir);
        let temp = format!(".{}.{}{PART}", place.name, uuid::Uuid::new_v4().simple());
        match beneath::open_file(&place.dir, &temp, OpenOptions::new().read(true).write(true).create_new(true), false) {
            Ok(file) => Ok(Some(Draft { file, temp })),
            Err(error) if refused(&error) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub(crate) fn discard(&self, draft: Draft) {
        let Draft { file, temp } = draft;
        drop(file);
        if let Some(place) = &self.held.place {
            _ = place.dir.remove_file(&temp);
        }
    }

    pub(crate) fn commit(&self, draft: Draft) -> Outcome<()> {
        let Some(place) = &self.held.place else {
            self.discard(draft);
            return Err(Failure::invalid("a draft belongs to a file with a folder"));
        };
        let _installing = self.held.installing.locked();
        let current = self.current();
        let finished = match &current {
            Some(current) => current.metadata().and_then(|info| save::keep(&draft.file, &info)).and_then(|()| {
                keep_attributes(current, &draft.file);
                draft.file.sync_all()
            }),
            None => draft.file.sync_all(),
        };
        let placed = finished.map_err(Failure::from).and_then(|()| self.still_there());
        let Draft { file, temp } = draft;
        let kept = kept_across_rename(file);
        before_rename(place);
        let renamed = placed.and_then(|()| match current {
            Some(_) => Ok(place.dir.rename(&temp, &place.dir, &place.name)?),
            None => beneath::rename_no_replace((&place.dir, &temp), (&place.dir, &place.name))
                .map_err(|error| if error.kind() == io::ErrorKind::AlreadyExists { self.taken() } else { error.into() }),
        });
        if let Err(failure) = renamed {
            _ = place.dir.remove_file(&temp);
            return Err(failure);
        }
        let installed = match kept {
            Some(file) => Ok(file),
            None => beneath::open_file(&place.dir, &place.name, OpenOptions::new().read(true).write(self.writable || self.held.asks), true),
        };
        match installed {
            Ok(file) => *self.held.file.locked() = Some(Arc::new(file)),
            Err(error) => log::warn!("{}: saved, but the new file does not open again ({error}); later saves will refuse", self.label),
        }
        Ok(beneath::sync(&place.dir)?)
    }

    pub(crate) fn pour(&self, scratch: &mut File) -> Outcome<()> {
        let _installing = self.held.installing.locked();
        let (file, staged) = match self.staged() {
            Some(staged) => (Arc::new(staged), true),
            None => (self.target()?, false),
        };
        scratch.seek(SeekFrom::Start(0))?;
        let mut buffer = vec![0; BUFFER];
        let mut offset = 0;
        loop {
            let read = match scratch.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error.into()),
            };
            write_all_at(&file, &buffer[..read], offset)?;
            offset += read as u64;
        }
        file.set_len(offset)?;
        Ok(if staged { file.sync_all() } else { file.sync_data() }?)
    }

    pub(crate) fn copy_into(&self, scratch: &mut File) -> io::Result<u64> {
        let Some(file) = self.current() else { return Ok(0) };
        let mut buffer = vec![0; BUFFER];
        let mut offset = 0;
        loop {
            let read = match read_at(&file, &mut buffer, offset) {
                Ok(0) => return Ok(offset),
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            scratch.write_all(&buffer[..read])?;
            offset += read as u64;
        }
    }
}

impl Place {
    fn of(path: &str) -> Option<Self> {
        let real = resolved(path);
        let path = std::path::Path::new(real.as_deref().unwrap_or(path));
        Self::in_folder(path.parent()?, path.file_name()?.to_str()?)
    }

    fn vacant(path: &str) -> Option<Self> {
        let path = std::path::Path::new(path);
        let name = path.file_name()?.to_str()?;
        let folder = path.parent().filter(|folder| !folder.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
        let real = resolved_folder(folder);
        Self::in_folder(real.as_deref().unwrap_or(folder), name)
    }

    fn in_folder(folder: &std::path::Path, name: &str) -> Option<Self> {
        let folder = if folder.as_os_str().is_empty() { std::path::Path::new(".") } else { folder };
        let text = folder.to_str()?;
        let dir = beneath::open_root(text).inspect_err(|error| log::warn!("{text}/{name}: its folder does not open ({error}); saves write in place")).ok()?;
        Some(Self { dir, name: name.to_owned(), folder: text.to_owned() })
    }
}

#[cfg(not(test))]
fn before_rename(_: &Place) {}

#[cfg(test)]
fn before_rename(place: &Place) {
    if let Some(make) = BEFORE_RENAME.with(|hook| hook.take()) {
        make(&place.folder, &place.name);
    }
}

#[cfg(test)]
thread_local! {
    static BEFORE_RENAME: std::cell::Cell<Option<fn(&str, &str)>> = const { std::cell::Cell::new(None) };
}

fn kept_across_rename(file: File) -> Option<File> {
    cfg_select! {
        windows => {
            drop(file);
            None
        }
        _ => Some(file),
    }
}

fn resolved_folder(folder: &std::path::Path) -> Option<std::path::PathBuf> {
    cfg_select! {
        unix => std::fs::canonicalize(folder).ok(),
        _ => {
            _ = folder;
            None
        }
    }
}

fn label_of(path: &str) -> String {
    std::path::Path::new(path).file_name().map_or_else(|| path.to_owned(), |name| name.to_string_lossy().into_owned())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_millis() as i64)
}

fn resolved(path: &str) -> Option<String> {
    cfg_select! {
        unix => {
            let real = std::fs::canonicalize(path).or_else(|_| {
                let path = std::path::Path::new(path);
                let name = path.file_name().ok_or(io::ErrorKind::NotFound)?;
                let folder = path.parent().filter(|folder| !folder.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
                Ok::<_, io::Error>(std::fs::canonicalize(folder)?.join(name))
            });
            real.ok()?.into_os_string().into_string().ok()
        }
        _ => {
            _ = path;
            None
        }
    }
}

fn refused(error: &io::Error) -> bool {
    if error.kind() == io::ErrorKind::PermissionDenied || error.kind() == io::ErrorKind::ReadOnlyFilesystem {
        return true;
    }
    cfg_select! {
        unix => rustix::io::Errno::from_io_error(error) == Some(rustix::io::Errno::PERM),
        _ => false,
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn keep_attributes(from: &File, to: &File) {
    let Ok(size) = rustix::fs::flistxattr_query(from) else { return };
    let mut names = vec![0; size];
    let Ok(listed) = rustix::fs::flistxattr(from, &mut names[..]) else { return };
    for name in names[..listed.min(names.len())].split(|byte| *byte == 0).filter(|name| !name.is_empty()) {
        let Ok(name) = std::ffi::CString::new(name) else { continue };
        let Ok(length) = rustix::fs::fgetxattr_query(from, name.as_c_str()) else { continue };
        let mut value = vec![0; length];
        let Ok(read) = rustix::fs::fgetxattr(from, name.as_c_str(), &mut value[..]) else { continue };
        _ = rustix::fs::fsetxattr(to, name.as_c_str(), &value[..read.min(value.len())], rustix::fs::XattrFlags::empty());
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn keep_attributes(_: &File, _: &File) {}

pub(in crate::runtime::fs) fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    cfg_select! {
        unix => std::os::unix::fs::FileExt::read_at(file, buf, offset),
        _ => std::os::windows::fs::FileExt::seek_read(file, buf, offset),
    }
}

fn write_at(file: &File, data: &[u8], offset: u64) -> io::Result<usize> {
    cfg_select! {
        unix => std::os::unix::fs::FileExt::write_at(file, data, offset),
        _ => std::os::windows::fs::FileExt::seek_write(file, data, offset),
    }
}

fn span(file: &File, offset: u64, length: u64) -> io::Result<Vec<u8>> {
    let mut data = vec![0; usize::try_from(length).map_err(io::Error::other)?];
    let mut filled = 0;
    while filled < data.len() {
        match read_at(file, &mut data[filled..], offset + filled as u64) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    data.truncate(filled);
    Ok(data)
}

fn write_all_at(file: &File, mut data: &[u8], mut offset: u64) -> io::Result<()> {
    while !data.is_empty() {
        match write_at(file, data, offset) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => {
                data = &data[written..];
                offset += written as u64;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::runtime::failure::Errno;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicU32;

    fn scratch(name: &str, contents: &[u8]) -> (PathBuf, PathBuf) {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("acde-lent-file-{name}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("doc.psd");
        std::fs::write(&path, contents).unwrap();
        (dir, path)
    }

    fn text(path: &std::path::Path) -> String {
        path.to_string_lossy().into_owned()
    }

    fn inode(path: &std::path::Path) -> u64 {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).unwrap().ino()
    }

    fn leftovers(dir: &std::path::Path) -> Vec<String> {
        let names = std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned());
        names.filter(|name| name.ends_with(PART)).collect()
    }

    #[test]
    fn a_lent_file_reads_ranges_and_replaces_itself_on_write() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, path) = scratch("rw", b"hello world");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        let lent = LentFile::open(&text(&path), true).unwrap();
        assert_eq!(lent.read().unwrap().data, b"hello world");
        let range = lent.read_range(Some(6), Some(100), &RangeOptions::default()).unwrap();
        assert_eq!((range.data.as_slice(), range.size), (&b"world"[..], 11));
        let before = inode(&path);
        lent.write(b"bye").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"bye");
        assert_ne!(inode(&path), before, "a save renames a new file over the old one");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o640);
        assert_eq!(lent.read().unwrap().data, b"bye", "the handle follows its own save");
        lent.write(b"again").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"again");
        assert!(leftovers(&dir).is_empty());
        _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_read_only_lent_file_refuses_writes() {
        let (dir, path) = scratch("ro", b"keep");
        let lent = LentFile::open(&text(&path), false).unwrap();
        assert_eq!(lent.write(b"x").err().map(|failure| failure.status), Some(403));
        assert!(!lent.grant(), "a file lent read-only is never granted");
        assert_eq!(std::fs::read(&path).unwrap(), b"keep");
        _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_opened_file_is_read_only_until_granted() {
        let (dir, path) = scratch("ask", b"opened");
        let lent = LentFile::open_asking(&text(&path)).unwrap();
        assert!(!lent.writable && lent.asks() && !lent.may_write());
        assert_eq!(lent.write(b"x").err().map(|failure| failure.status), Some(403));
        assert_eq!(std::fs::read(&path).unwrap(), b"opened");
        let shared = lent.clone();
        assert!(lent.grant());
        assert!(shared.may_write() && !shared.asks(), "every clone of the lent file sees the grant");
        shared.write(b"saved").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"saved");
        _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_that_cannot_be_written_is_opened_without_asking() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, path) = scratch("locked", b"locked");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
        let lent = LentFile::open_asking(&text(&path)).unwrap();
        let root = std::fs::OpenOptions::new().write(true).open(&path).is_ok();
        assert_eq!(lent.asks(), root);
        assert_eq!(lent.grant(), root);
        _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_save_stops_when_the_file_was_moved_or_deleted() {
        let (dir, path) = scratch("moved", b"original");
        let lent = LentFile::open(&text(&path), true).unwrap();
        let moved = dir.join("renamed.psd");
        std::fs::rename(&path, &moved).unwrap();
        let failure = lent.write(b"lost?").unwrap_err();
        assert_eq!((failure.status, failure.errno), (404, Errno::Noent), "{}", failure.message);
        assert_eq!(std::fs::read(&moved).unwrap(), b"original", "the moved file is not written behind the page's back");
        assert!(!path.exists());
        std::fs::remove_file(&moved).unwrap();
        assert_eq!(lent.write(b"lost?").unwrap_err().status, 404);
        assert!(leftovers(&dir).is_empty());
        _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_save_stops_when_another_program_replaced_the_file() {
        let (dir, path) = scratch("replaced", b"original");
        let lent = LentFile::open(&text(&path), true).unwrap();
        let other = dir.join("other.tmp");
        std::fs::write(&other, b"theirs").unwrap();
        std::fs::rename(&other, &path).unwrap();
        assert_eq!(lent.write(b"mine").unwrap_err().errno, Errno::Conflict);
        assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
        assert!(leftovers(&dir).is_empty());
        _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_draft_that_is_never_committed_leaves_the_original_whole() {
        let (dir, path) = scratch("crash", b"original contents");
        let lent = LentFile::open(&text(&path), true).unwrap();
        let mut draft = lent.draft().unwrap().unwrap();
        draft.file.write_all(b"half of the new").unwrap();
        drop(draft);
        assert_eq!(std::fs::read(&path).unwrap(), b"original contents");
        assert_eq!(leftovers(&dir).len(), 1, "the draft sits next to the file until a later write sweeps it");
        _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_descriptor_without_a_folder_is_written_in_place() {
        let (dir, path) = scratch("fd", b"descriptor");
        let fd: std::os::fd::OwnedFd = std::fs::OpenOptions::new().read(true).write(true).open(&path).unwrap().into();
        let lent = LentFile::from_fd("file".into(), "doc.psd".into(), true, fd);
        let before = inode(&path);
        lent.write(b"in place").unwrap();
        assert_eq!((std::fs::read(&path).unwrap(), inode(&path)), (b"in place".to_vec(), before));
        assert!(lent.folder().is_none() && !lent.asks());
        _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_staged_draft_takes_the_next_write_and_a_reopened_file_takes_its_place() {
        let (dir, path) = scratch("staged", b"original");
        let fd: std::os::fd::OwnedFd = std::fs::OpenOptions::new().read(true).write(true).open(&path).unwrap().into();
        let lent = LentFile::from_fd("file".into(), "doc.psd".into(), true, fd);
        let clone = lent.clone();
        let draft = dir.join("draft");
        lent.stage(std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&draft).unwrap());
        clone.write(b"staged").unwrap();
        assert_eq!((std::fs::read(&path).unwrap(), std::fs::read(&draft).unwrap()), (b"original".to_vec(), b"staged".to_vec()));
        std::fs::rename(&draft, &path).unwrap();
        lent.reopened(std::fs::File::open(&path).unwrap());
        assert_eq!(clone.read().unwrap().data, b"staged");
        lent.stage(std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&draft).unwrap());
        let mut scratch_file = tempfile_in(&dir, b"poured");
        clone.pour(&mut scratch_file).unwrap();
        assert_eq!((std::fs::read(&path).unwrap(), std::fs::read(&draft).unwrap()), (b"staged".to_vec(), b"poured".to_vec()));
        _ = std::fs::remove_dir_all(dir);
    }

    fn listed(dir: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_free_name_chosen_to_save_is_made_by_the_first_write_only() {
        let (dir, _) = scratch("unwritten", b"");
        let path = dir.join("new.psd");
        let lent = LentFile::open_to_save(&text(&path)).unwrap();
        assert!(lent.unwritten() && lent.may_write() && lent.label == "new.psd");
        assert_eq!(listed(&dir), ["doc.psd"], "choosing a free name makes no file");
        let contents = lent.read().unwrap();
        assert_eq!((contents.data.len(), contents.version.as_str()), (0, UNWRITTEN));
        let range = lent.read_range(Some(0), Some(10), &RangeOptions { if_version: Some(UNWRITTEN.to_owned()) }).unwrap();
        assert_eq!((range.data.len(), range.size), (0, 0));
        assert_eq!(lent.identity().unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(lent.folder().as_deref(), std::fs::canonicalize(&dir).unwrap().to_str());
        lent.write(b"first").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        assert!(!lent.unwritten());
        assert_eq!(lent.identity().unwrap().1, inode(&path), "the handle holds the file its write made");
        assert_eq!(
            lent.read_range(Some(0), Some(1), &RangeOptions { if_version: Some(UNWRITTEN.to_owned()) }).err().map(|failure| failure.errno),
            Some(Errno::Conflict)
        );
        lent.write(b"second").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        assert_eq!(listed(&dir), ["doc.psd", "new.psd"]);
        _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_save_target_dropped_without_a_write_leaves_nothing_behind() {
        let (dir, _) = scratch("cancelled", b"");
        let lent = LentFile::open_to_save(&text(&dir.join("new.psd"))).unwrap();
        let draft = lent.draft().unwrap().unwrap();
        lent.discard(draft);
        drop(lent);
        assert_eq!(listed(&dir), ["doc.psd"]);
        _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_existing_file_chosen_to_save_is_untouched_until_written() {
        use std::os::unix::fs::MetadataExt;
        let (dir, path) = scratch("existing", b"original");
        let before = std::fs::metadata(&path).unwrap();
        let lent = LentFile::open_to_save(&text(&path)).unwrap();
        let after = std::fs::metadata(&path).unwrap();
        assert!(!lent.unwritten());
        assert_eq!((after.len(), after.ino(), after.mtime(), after.mtime_nsec()), (before.len(), before.ino(), before.mtime(), before.mtime_nsec()));
        assert_eq!(lent.read().unwrap().data, b"original");
        drop(lent);
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_free_name_another_program_takes_before_the_first_write_is_not_replaced() {
        let (dir, _) = scratch("taken", b"");
        let path = dir.join("new.psd");
        let lent = LentFile::open_to_save(&text(&path)).unwrap();
        std::fs::write(&path, b"theirs").unwrap();
        let failure = lent.write(b"mine").unwrap_err();
        assert_eq!(failure.errno, Errno::Conflict, "{}", failure.message);
        assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
        let draft = {
            std::fs::remove_file(&path).unwrap();
            let mut draft = lent.draft().unwrap().unwrap();
            draft.file.write_all(b"mine").unwrap();
            draft
        };
        std::fs::write(&path, b"theirs again").unwrap();
        assert_eq!(lent.commit(draft).unwrap_err().errno, Errno::Conflict, "the rename does not replace a file made after the draft");
        assert_eq!(std::fs::read(&path).unwrap(), b"theirs again");
        assert!(lent.unwritten() && leftovers(&dir).is_empty());
        _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_free_name_is_not_made_in_place_when_its_folder_refuses_drafts() {
        let (dir, _) = scratch("in-place", b"");
        let path = dir.join("new.psd");
        let lent = LentFile::open_to_save(&text(&path)).unwrap();
        let mut scratch_file = tempfile_in(&dir, b"poured");
        let failure = lent.pour(&mut scratch_file).unwrap_err();
        assert_eq!(failure.status, 403, "{}", failure.message);
        assert!(!path.exists() && lent.unwritten());
        _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_name_another_program_takes_between_the_last_check_and_the_rename_is_not_replaced() {
        let (dir, _) = scratch("late", b"");
        let path = dir.join("new.psd");
        let lent = LentFile::open_to_save(&text(&path)).unwrap();
        BEFORE_RENAME.with(|hook| hook.set(Some(|folder, name| std::fs::write(std::path::Path::new(folder).join(name), b"theirs").unwrap())));
        let failure = lent.write(b"mine").unwrap_err();
        assert_eq!(failure.errno, Errno::Conflict, "{}", failure.message);
        assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
        assert!(lent.unwritten() && leftovers(&dir).is_empty());
        _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_saved_file_is_held_by_the_draft_that_became_it() {
        let (dir, path) = scratch("held", b"original");
        let lent = LentFile::open_to_save(&text(&path)).unwrap();
        lent.write(b"saved").unwrap();
        let installed = inode(&path);
        std::fs::rename(&path, dir.join("moved.psd")).unwrap();
        std::fs::write(&path, b"theirs").unwrap();
        assert_eq!(lent.identity().unwrap().1, installed, "the handle holds the renamed draft, not whatever the name opens later");
        assert_eq!(lent.read().unwrap().data, b"saved");
        let fresh = LentFile::open_to_save(&text(&dir.join("fresh.psd"))).unwrap();
        fresh.write(b"made").unwrap();
        assert_eq!(fresh.identity().unwrap().1, inode(&dir.join("fresh.psd")));
        _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_free_name_picked_through_a_linked_folder_keeps_the_chosen_name() {
        let (dir, _) = scratch("linked-folder", b"");
        std::fs::create_dir(dir.join("real")).unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();
        let lent = LentFile::open_to_save(&text(&dir.join("link").join("new.psd"))).unwrap();
        assert_eq!(lent.folder().as_deref(), std::fs::canonicalize(dir.join("real")).unwrap().to_str());
        lent.write(b"made").unwrap();
        assert_eq!(std::fs::read(dir.join("real").join("new.psd")).unwrap(), b"made");
        _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_name_that_is_a_dangling_link_is_not_chosen_as_free() {
        let (dir, _) = scratch("dangling", b"");
        let link = dir.join("link.psd");
        std::os::unix::fs::symlink(dir.join("nowhere.psd"), &link).unwrap();
        assert!(LentFile::open_to_save(&text(&link)).is_err());
        assert!(!dir.join("nowhere.psd").exists());
        _ = std::fs::remove_dir_all(dir);
    }

    fn tempfile_in(dir: &std::path::Path, contents: &[u8]) -> File {
        let path = dir.join("scratch");
        std::fs::write(&path, contents).unwrap();
        std::fs::OpenOptions::new().read(true).write(true).open(path).unwrap()
    }

    #[test]
    fn a_folder_that_refuses_new_files_falls_back_to_writing_in_place() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, path) = scratch("sealed", b"sealed");
        let lent = LentFile::open(&text(&path), true).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let before = inode(&path);
        let written = lent.write(b"still saved");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        written.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"still saved");
        let root = inode(&path) != before;
        assert!(root || leftovers(&dir).is_empty());
        _ = std::fs::remove_dir_all(dir);
    }
}
