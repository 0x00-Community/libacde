use super::FsError;
use super::access::lent::LentFile;
#[cfg(not(windows))]
use super::path::NodePath;
use super::path::same_folder;
use super::ranged::{OpenWrite, Opened, Range, RangeOptions, Writes};
use super::workspace::{Contents, EntryKind, FinderRoot, WorkspaceFs, WriteOptions};
use crate::runtime::failure::{Errno, Failure, Outcome};
use crate::runtime::sync::Locked;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct PickedFolders {
    lent: Option<super::Workspace>,
    roots: Arc<Mutex<Vec<FinderRoot>>>,
    writes: Writes,
}

type Picked<T> = std::result::Result<T, FsError>;

pub struct Dropped {
    pub name: String,
    pub label: String,
    pub kind: EntryKind,
    pub writable: bool,
}

const LENT: &str = "lent:";
const LENT_FILE: &str = "lent-file:";

impl PickedFolders {
    pub fn lent_from(workspace: Option<super::Workspace>) -> Self {
        Self { lent: workspace, ..Self::default() }
    }

    pub fn add(&self, path: &str) -> Picked<String> {
        let path = super::access::folder::existing(path, "picked")?;
        let mut roots = self.roots.locked();
        if let Some(known) = roots.iter().find(|root| same_folder(&root.path, &path)) {
            return Ok(known.path.clone());
        }
        roots.push(WorkspaceFs::folder(&path));
        Ok(path)
    }

    pub fn lend_dropped(&self, paths: &[String]) -> Vec<Dropped> {
        let Some(workspace) = &self.lent else { return Vec::new() };
        let Some(owner) = workspace.owner() else { return Vec::new() };
        paths
            .iter()
            .filter_map(|path| lend_path(workspace, owner, path, false).inspect_err(|error| log::warn!("{owner}: a dropped item is not lent: {error}")).ok()?)
            .collect()
    }

    fn lent_file(&self, path: &str) -> Option<Picked<LentFile>> {
        let name = path.strip_prefix(LENT_FILE)?;
        let file = self.lent.as_ref().and_then(|workspace| workspace.lent_file(name));
        Some(file.ok_or_else(|| Failure::http(403, "not a file lent to this app").into()))
    }

    fn locate(&self, path: &str) -> Outcome<(FinderRoot, String)> {
        if let Some(key) = path.strip_prefix(LENT) {
            let (name, relative) = key.split_once('/').unwrap_or((key, ""));
            let root = self.lent.as_ref().and_then(|workspace| workspace.lent_root(name));
            return root.map(|root| (root, relative.to_owned())).ok_or_else(|| Failure::http(403, "not a folder lent to this app"));
        }
        let inside = self
            .roots
            .locked()
            .iter()
            .filter_map(|root| within(path, &root.path).map(|relative| (root.clone(), relative)))
            .max_by_key(|(root, _)| root.path.len());
        inside.ok_or_else(|| Failure::http(403, "not inside a folder the user picked"))
    }

    pub fn export(&self, path: &str) -> Picked<super::Outgoing> {
        if let Some(file) = self.lent_file(path) {
            let file = file?;
            return Ok(super::Outgoing::file(&file.label, file.file().map_err(Failure::from)?));
        }
        let (root, relative) = self.locate(path)?;
        Ok(super::Outgoing::beneath(&root, &relative)?)
    }

    pub fn same(&self, a: &str, b: &str, kind: EntryKind) -> Picked<bool> {
        let (a, b) = (self.identity(a, kind)?, self.identity(b, kind)?);
        Ok(a.is_some() && a == b)
    }

    fn identity(&self, path: &str, kind: EntryKind) -> Picked<Option<(u64, u64)>> {
        if let Some(file) = self.lent_file(path) {
            let file = file?;
            if kind != EntryKind::File {
                return Err(Failure::invalid("a lent file is a file").into());
            }
            if file.unwritten() {
                return Ok(None);
            }
            return Ok(Some(file.identity().map_err(Failure::from)?));
        }
        let (root, relative) = self.locate(path)?;
        Ok(Some(WorkspaceFs::identity_in(&root, &relative, kind)?))
    }

    pub fn entries(&self, dir: &str) -> Picked<Vec<(String, EntryKind)>> {
        let (root, relative) = self.locate(dir)?;
        Ok(WorkspaceFs::children_in(&root, &relative)?)
    }

    pub fn child(&self, dir: &str, name: &str, create: Option<EntryKind>) -> Picked<Option<EntryKind>> {
        let (root, relative) = self.locate(dir)?;
        Ok(WorkspaceFs::child_in(&root, &relative, name, create)?)
    }

    pub fn remove(&self, dir: &str, name: &str, recursive: bool) -> Picked<bool> {
        let (root, relative) = self.locate(dir)?;
        Ok(WorkspaceFs::remove_child_in(&root, &relative, name, recursive)?)
    }

    pub fn read(&self, path: &str) -> Picked<Option<Contents>> {
        if let Some(file) = self.lent_file(path) {
            return Ok(Some(file?.read()?));
        }
        let (root, relative) = self.locate(path)?;
        match WorkspaceFs::read_bytes_in(&root, &relative) {
            Ok(contents) => Ok(Some(contents)),
            Err(failure) if failure.errno == Errno::Noent => Ok(None),
            Err(failure) => Err(failure.into()),
        }
    }

    pub fn write(&self, path: &str, data: &[u8]) -> Picked<()> {
        if let Some(file) = self.lent_file(path) {
            return Ok(file?.write(data)?);
        }
        let (root, relative) = self.locate(path)?;
        WorkspaceFs::write_file_in(&root, &relative, data, &WriteOptions::default())?;
        Ok(())
    }

    pub fn read_range(&self, path: &str, offset: Option<u64>, length: Option<u64>, version: Option<String>) -> Picked<Option<Range>> {
        let options = RangeOptions { if_version: version };
        if let Some(file) = self.lent_file(path) {
            return Ok(Some(file?.read_range(offset, length, &options)?));
        }
        let (root, relative) = self.locate(path)?;
        match WorkspaceFs::read_range_in(&root, &relative, offset, length, &options) {
            Ok(range) => Ok(Some(range)),
            Err(failure) if failure.errno == Errno::Noent => Ok(None),
            Err(failure) => Err(failure.into()),
        }
    }

    pub fn open_write(&self, path: &str, keep_existing_data: bool) -> Picked<Opened> {
        if let Some(file) = self.lent_file(path) {
            return Ok(self.writes.open_lent(&file?, keep_existing_data)?);
        }
        let (root, relative) = self.locate(path)?;
        Ok(self.writes.open_in(&root, &relative, &OpenWrite { keep_existing_data, ..OpenWrite::default() })?)
    }

    pub fn write_chunk(&self, id: &str, offset: Option<u64>, data: &[u8]) -> Picked<()> {
        Ok(self.writes.chunk(id, offset, data)?)
    }

    pub fn truncate_write(&self, id: &str, size: Option<u64>) -> Picked<()> {
        Ok(self.writes.truncate(id, size)?)
    }

    pub fn commit_write(&self, id: &str) -> Picked<()> {
        self.writes.commit(id)?;
        Ok(())
    }

    pub fn abort_write(&self, id: &str) -> Picked<()> {
        Ok(self.writes.abort(id)?)
    }
}

fn opened<T>(writable: bool, open: impl Fn(bool) -> std::io::Result<T>) -> std::io::Result<(T, bool)> {
    match open(writable) {
        Ok(done) => Ok((done, writable)),
        Err(_) if writable => Ok((open(false)?, false)),
        Err(error) => Err(error),
    }
}

pub(crate) fn lend_path(workspace: &super::Workspace, owner: &str, path: &str, writable: bool) -> Result<Option<Dropped>, String> {
    let info = std::fs::symlink_metadata(path).map_err(|error| format!("{path}: {error}"))?;
    let label = std::path::Path::new(path).file_name().map_or_else(|| path.to_owned(), |name| name.to_string_lossy().into_owned());
    let failed = |error: std::io::Error| format!("{path}: {error}");
    let refused = |failure: Failure| failure.message;
    let (name, kind, writable) = if info.is_dir() {
        let (root, writable) = opened(writable, |w| super::LentRoot::open(label.clone(), w, path)).map_err(failed)?;
        (workspace.lend(owner, root).map_err(refused)?, EntryKind::Directory, writable)
    } else if info.is_file() {
        let (file, writable) = opened(writable, |w| LentFile::open(path, w)).map_err(failed)?;
        (workspace.lend_file(owner, file).map_err(refused)?, EntryKind::File, writable)
    } else {
        return Ok(None);
    };
    Ok(Some(Dropped { name, label, kind, writable }))
}

#[cfg(windows)]
fn within(path: &str, root: &str) -> Option<String> {
    super::path::windows_within(std::path::Path::new(path), root)
}

#[cfg(not(windows))]
fn within(path: &str, root: &str) -> Option<String> {
    path.within(root).map(str::to_owned)
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn picked_folders_match_ignoring_case_and_separators() {
        let base = std::env::temp_dir().join(format!("acde-picked-case-{}", std::process::id()));
        let picked = base.join("Picked");
        std::fs::create_dir_all(picked.join("Sub")).unwrap();
        std::fs::create_dir_all(base.join("Picked2")).unwrap();
        std::fs::write(picked.join("Sub").join("Note.md"), b"n").unwrap();
        let folders = PickedFolders::default();
        let root = folders.add(picked.to_str().unwrap()).unwrap();
        let lower = root.to_lowercase();
        let upper_slashes = root.replace('\\', "/").to_uppercase();
        assert_eq!(folders.read(&format!("{lower}\\sub\\note.md")).unwrap().unwrap().data, b"n");
        assert_eq!(folders.read(&format!("{upper_slashes}/Sub/Note.md")).unwrap().unwrap().data, b"n");
        assert_eq!(folders.entries(&root.to_uppercase()).unwrap().len(), 1);
        assert_eq!(folders.entries(&format!("{lower}2")).err().map(|error| error.code), Some("EACCES"));
        assert_eq!(folders.add(&root.to_uppercase()).unwrap(), root);
        assert_eq!(folders.roots.locked().len(), 1);
        _ = std::fs::remove_dir_all(base);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::path::Path;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn scratch() -> String {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("acde-picked-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(dir.join("picked")).unwrap();
        dir.to_string_lossy().into_owned()
    }

    fn code<T>(result: Picked<T>) -> &'static str {
        result.err().map_or("ok", |error| error.code)
    }

    #[test]
    fn only_inside_a_picked_folder() {
        let base = scratch();
        let picked = base.join("picked");
        let folders = PickedFolders::default();
        assert_eq!(code(folders.entries(&picked)), "EACCES");
        assert_eq!(folders.add(&format!("{picked}/")).unwrap(), picked);
        assert!(folders.entries(&picked).unwrap().is_empty());
        assert_eq!(code(folders.entries(&base)), "EACCES");
        assert_eq!(code(folders.read(&format!("{picked}x/a"))), "EACCES");
        assert_eq!(code(folders.add("relative")), "EINVAL");
        _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn children_are_created_listed_read_and_removed() {
        let base = scratch();
        let picked = base.join("picked");
        let folders = PickedFolders::default();
        folders.add(&picked).unwrap();
        assert_eq!(folders.child(&picked, "a.txt", None).unwrap(), None);
        assert_eq!(folders.child(&picked, "a.txt", Some(EntryKind::File)).unwrap(), Some(EntryKind::File));
        assert_eq!(folders.child(&picked, "sub", Some(EntryKind::Directory)).unwrap(), Some(EntryKind::Directory));
        assert_eq!(folders.child(&picked, "sub", Some(EntryKind::File)).unwrap(), Some(EntryKind::Directory));
        let sub = picked.join("sub");
        assert_eq!(folders.child(&sub, "deep", Some(EntryKind::Directory)).unwrap(), Some(EntryKind::Directory));
        folders.write(&sub.join("deep/n.md"), b"# n").unwrap();
        let read = folders.read(&sub.join("deep/n.md")).unwrap().unwrap();
        assert_eq!(read.data, b"# n");
        assert!(folders.read(&sub.join("gone.md")).unwrap().is_none());
        let mut names = folders.entries(&picked).unwrap();
        names.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(names, [("a.txt".to_string(), EntryKind::File), ("sub".to_string(), EntryKind::Directory)]);
        assert_eq!(code(folders.remove(&picked, "sub", false)), "ENOTEMPTY");
        assert!(folders.remove(&picked, "sub", true).unwrap());
        assert!(!folders.remove(&picked, "sub", true).unwrap());
        assert_eq!(code(folders.child(&picked, "..", None)), "EINVAL");
        assert_eq!(code(folders.child(&picked, "a/b", None)), "EINVAL");
        _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_lent_key_reaches_the_folder_lent_to_this_app_only() {
        let base = scratch();
        let picked = base.join("picked");
        std::fs::write(Path::new(&picked).join("a.txt"), b"a").unwrap();
        let all = crate::runtime::fs::Workspace::at(&base);
        let root = crate::runtime::LentRoot::open("Picked".into(), false, &picked).unwrap();
        assert_eq!(all.lend("viewer", root).unwrap(), "work");
        let folders = PickedFolders::lent_from(Some(all.files(crate::runtime::Files::new(&[], false), "viewer")));
        assert_eq!(folders.read("lent:work/a.txt").unwrap().unwrap().data, b"a");
        assert_eq!(folders.entries("lent:work").unwrap(), [("a.txt".to_string(), EntryKind::File)]);
        assert_eq!(code(folders.write("lent:work/b.txt", b"b")), "EACCES");
        assert_eq!(code(folders.read("lent:work/../x")), "EINVAL");
        assert_eq!(code(folders.read("lent:other/a.txt")), "EACCES");
        let stranger = PickedFolders::lent_from(Some(all.files(crate::runtime::Files::new(&[], false), "stranger")));
        assert_eq!(code(stranger.read("lent:work/a.txt")), "EACCES");
        assert_eq!(code(PickedFolders::default().read("lent:work/a.txt")), "EACCES");
        _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_lent_file_is_reached_by_its_name_and_written_on_commit() {
        let base = scratch();
        let path = base.join("note.txt");
        std::fs::write(&path, b"old").unwrap();
        let all = crate::runtime::fs::Workspace::at(&base);
        assert_eq!(all.lend_file("viewer", LentFile::open(&path, true).unwrap()).unwrap(), "file");
        assert_eq!(all.lend_file("viewer", LentFile::open(&path, false).unwrap()).unwrap(), "file-2");
        let folders = PickedFolders::lent_from(Some(all.files(crate::runtime::Files::new(&[], false), "viewer")));
        assert_eq!(folders.read("lent-file:file").unwrap().unwrap().data, b"old");
        let opened = folders.open_write("lent-file:file", true).unwrap();
        assert_eq!(opened.size, 3);
        folders.truncate_write(&opened.id, Some(1)).unwrap();
        folders.write_chunk(&opened.id, Some(1), b"k").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        assert_eq!(drafts(&base).len(), 1, "the draft is written next to the file");
        let before = inode(&path);
        folders.commit_write(&opened.id).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"ok");
        assert!(drafts(&base).is_empty() && inode(&path) != before, "the draft was renamed over the file");
        assert_eq!(code(folders.write("lent-file:file-2", b"x")), "EACCES");
        assert_eq!(code(folders.open_write("lent-file:file-2", false)), "EACCES");
        let stranger = PickedFolders::lent_from(Some(all.files(crate::runtime::Files::new(&[], false), "stranger")));
        assert_eq!(code(stranger.read("lent-file:file")), "EACCES");
        assert!(all.unlend("viewer", "file"));
        assert_eq!(code(folders.read("lent-file:file")), "EACCES");
        _ = std::fs::remove_dir_all(base);
    }

    fn drafts(dir: &str) -> Vec<String> {
        let names = std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned());
        names.filter(|name| name.ends_with(".acde-part")).collect()
    }

    fn inode(path: &str) -> u64 {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).unwrap().ino()
    }

    #[test]
    fn an_opened_file_takes_chunks_only_after_a_grant_and_not_once_it_moved() {
        let base = scratch();
        let path = base.join("poster.psd");
        std::fs::write(&path, b"old").unwrap();
        let all = crate::runtime::fs::Workspace::at(&base);
        let lent = LentFile::open_asking(&path).unwrap();
        assert_eq!(all.lend_file("editor", lent.clone()).unwrap(), "file");
        let folders = PickedFolders::lent_from(Some(all.files(crate::runtime::Files::new(&[], false), "editor")));
        assert_eq!(code(folders.open_write("lent-file:file", false)), "EACCES");
        assert!(all.lent_file_of("editor", "file").unwrap().grant());
        let opened = folders.open_write("lent-file:file", false).unwrap();
        folders.write_chunk(&opened.id, Some(0), b"new").unwrap();
        std::fs::rename(&path, base.join("moved.psd")).unwrap();
        assert_eq!(code(folders.commit_write(&opened.id)), "ENOENT");
        assert_eq!(std::fs::read(base.join("moved.psd")).unwrap(), b"old");
        assert!(drafts(&base).is_empty());
        assert_eq!(code(folders.open_write("lent-file:file", false)), "ENOENT");
        _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn dropped_items_are_lent_read_only_to_this_app() {
        let base = scratch();
        let picked = base.join("picked");
        std::fs::write(Path::new(&picked).join("a.txt"), b"a").unwrap();
        let all = crate::runtime::fs::Workspace::at(&base);
        let folders = PickedFolders::lent_from(Some(all.files(crate::runtime::Files::new(&[], false), "viewer")));
        let dropped = folders.lend_dropped(&[picked.clone(), picked.join("a.txt"), base.join("gone")]);
        let names: Vec<(&str, EntryKind)> = dropped.iter().map(|item| (item.name.as_str(), item.kind)).collect();
        assert_eq!(names, [("work", EntryKind::Directory), ("file", EntryKind::File)]);
        assert_eq!(folders.read("lent:work/a.txt").unwrap().unwrap().data, b"a");
        assert_eq!(folders.read("lent-file:file").unwrap().unwrap().data, b"a");
        assert_eq!(code(folders.write("lent-file:file", b"x")), "EACCES");
        assert!(PickedFolders::default().lend_dropped(&[picked]).is_empty());
        _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_path_is_lent_writable_when_it_can_be_and_read_only_otherwise() {
        use std::os::unix::fs::PermissionsExt;
        let base = scratch();
        let (open, kept) = (base.join("picked/open.txt"), base.join("picked/kept.txt"));
        std::fs::write(&open, b"o").unwrap();
        std::fs::write(&kept, b"k").unwrap();
        std::fs::set_permissions(&kept, std::fs::Permissions::from_mode(0o444)).unwrap();
        let all = crate::runtime::fs::Workspace::at(&base);
        let lent = |path: &str| all.lend_path("editor", path, true).unwrap().unwrap();
        assert!(lent(&open).writable);
        let root_writes = std::fs::OpenOptions::new().write(true).open(&kept).is_ok();
        assert_eq!(lent(&kept).writable, root_writes);
        assert_eq!(lent(&base.join("picked")).kind, EntryKind::Directory);
        assert!(all.lend_path("editor", &base.join("gone"), true).is_err());
        assert!(!all.lend_path("editor", &open, false).unwrap().unwrap().writable);
        _ = std::fs::remove_dir_all(base);
    }

    struct Lender {
        all: crate::runtime::fs::Workspace,
        folders: PickedFolders,
    }

    impl Lender {
        fn new(base: &str) -> Self {
            let all = crate::runtime::fs::Workspace::at(base);
            let folders = PickedFolders::lent_from(Some(all.files(crate::runtime::Files::new(&[], false), "editor")));
            Self { all, folders }
        }

        fn file(&self, path: &str) -> String {
            format!("{LENT_FILE}{}", self.all.lend_file("editor", LentFile::open_asking(path).unwrap()).unwrap())
        }

        fn saved(&self, path: &str) -> String {
            format!("{LENT_FILE}{}", self.all.lend_file("editor", LentFile::open_to_save(path).unwrap()).unwrap())
        }

        fn folder(&self, path: &str) -> String {
            format!("{LENT}{}", self.all.lend("editor", crate::runtime::LentRoot::open(String::new(), false, path).unwrap()).unwrap())
        }

        fn same(&self, a: &str, b: &str) -> bool {
            self.folders.same(a, b, EntryKind::File).unwrap()
        }
    }

    #[test]
    fn one_file_reached_by_two_picks_aliases_and_links_is_the_same_entry() {
        let base = scratch();
        let path = base.join("picked/poster.psd");
        std::fs::write(&path, b"psd").unwrap();
        std::fs::write(base.join("picked/other.psd"), b"psd").unwrap();
        symlink(&path, base.join("link.psd")).unwrap();
        std::fs::hard_link(&path, base.join("picked/hard.psd")).unwrap();
        symlink(base.join("picked"), base.join("alias")).unwrap();
        let lender = Lender::new(&base);
        let opened = lender.file(&path);
        let again = lender.saved(&path);
        assert_ne!(opened, again, "every pick is lent under a new name");
        assert!(lender.same(&opened, &again), "the same path picked twice");
        assert!(lender.same(&opened, &lender.file(&base.join("link.psd"))), "a symlink and its target");
        assert!(lender.same(&opened, &lender.file(&base.join("picked/hard.psd"))), "two hard links");
        assert!(lender.same(&opened, &lender.file(&base.join("alias/poster.psd"))), "a path through a linked folder, like /var and /private/var");
        assert!(lender.same(&opened, &lender.file(&format!("{base}/picked/../picked/./poster.psd"))), "a path with . and ..");
        assert!(!lender.same(&opened, &lender.file(&base.join("picked/other.psd"))), "another file with the same bytes");
        let dropped = lender.folders.lend_dropped(std::slice::from_ref(&path));
        assert!(lender.same(&opened, &format!("{LENT_FILE}{}", dropped[0].name)), "a dropped file and the picked one");
        let folder = lender.folder(&base.join("picked"));
        assert!(lender.same(&opened, &format!("{folder}/poster.psd")), "a file in a lent folder and the same file lent alone");
        assert!(lender.same(&format!("{folder}/hard.psd"), &format!("{folder}/poster.psd")), "two links in a lent folder");
        _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_save_target_not_yet_written_is_the_same_entry_only_as_itself_until_its_first_write() {
        let base = scratch();
        let path = base.join("picked/new.psd");
        let lender = Lender::new(&base);
        let unwritten = lender.saved(&path);
        let twice = lender.saved(&path);
        assert!(!Path::new(&path).exists(), "choosing a free name makes no file");
        assert!(!lender.same(&unwritten, &twice), "two picks of a free name reach no file yet");
        let folder = lender.folder(&base.join("picked"));
        assert!(!lender.folders.same(&unwritten, &format!("{folder}/new.psd"), EntryKind::File).unwrap_or(false), "nor the free name in a lent folder");
        lender.folders.write(&unwritten, b"made").unwrap();
        let opened = lender.file(&path);
        assert!(lender.same(&unwritten, &opened), "once written, the path reaches the file the handle made");
        assert!(lender.same(&unwritten, &format!("{folder}/new.psd")));
        assert_eq!(lender.folders.write(&twice, b"late").unwrap_err().status, 409, "the other pick does not replace the file the first one made");
        assert!(!lender.same(&twice, &opened));
        assert_eq!(std::fs::read(&path).unwrap(), b"made");
        _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_writable_stream_on_a_free_name_makes_the_file_when_it_closes() {
        let base = scratch();
        let path = base.join("picked/stream.psd");
        let lender = Lender::new(&base);
        let aborted = lender.saved(&path);
        let id = lender.folders.open_write(&aborted, true).unwrap().id;
        lender.folders.write_chunk(&id, Some(0), b"never").unwrap();
        lender.folders.abort_write(&id).unwrap();
        assert!(std::fs::read_dir(base.join("picked")).unwrap().next().is_none(), "an aborted stream leaves the folder as it was");
        let key = lender.saved(&path);
        let opened = lender.folders.open_write(&key, true).unwrap();
        assert_eq!(opened.size, 0, "keepExistingData of an unwritten file keeps nothing");
        lender.folders.write_chunk(&opened.id, Some(0), b"closed").unwrap();
        assert!(!Path::new(&path).exists(), "nothing appears before close");
        lender.folders.commit_write(&opened.id).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"closed");
        _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_name_that_differs_only_in_case_is_the_same_entry_where_the_volume_ignores_case() {
        let base = scratch();
        let path = base.join("picked/Poster.psd");
        std::fs::write(&path, b"psd").unwrap();
        let lender = Lender::new(&base);
        let opened = lender.file(&path);
        let lower = base.join("picked/poster.psd");
        match std::fs::metadata(&lower) {
            Ok(_) => assert!(lender.same(&opened, &lender.file(&lower))),
            Err(_) => {
                std::fs::write(&lower, b"psd").unwrap();
                assert!(!lender.same(&opened, &lender.file(&lower)), "a case-sensitive volume has two files");
            }
        }
        _ = std::fs::remove_dir_all(base);
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn system_folders_reached_through_their_links_are_the_same_entry() {
        let base = scratch();
        let lender = Lender::new(&base);
        let hosts = lender.file("/etc/hosts");
        assert!(lender.same(&hosts, &lender.file("/private/etc/hosts")));
        let (var, private) = (lender.folder("/var"), lender.folder("/private/var"));
        assert!(lender.folders.same(&var, &private, EntryKind::Directory).unwrap());
        let copy = base.join("hosts");
        std::fs::write(&copy, std::fs::read("/etc/hosts").unwrap()).unwrap();
        assert!(!lender.same(&hosts, &lender.file(&copy)), "a copy, on another volume when the scratch folder is not on the system volume");
        _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_file_replaced_by_a_rename_or_deleted_and_made_again_is_another_entry() {
        let base = scratch();
        let path = base.join("picked/poster.psd");
        std::fs::write(&path, b"old").unwrap();
        let lender = Lender::new(&base);
        let opened = lender.file(&path);
        std::fs::write(base.join("picked/.poster.tmp"), b"theirs").unwrap();
        std::fs::rename(base.join("picked/.poster.tmp"), &path).unwrap();
        let after = lender.file(&path);
        assert!(!lender.same(&opened, &after), "another program replaced the file: the handle still reads the old one");
        assert_eq!(lender.folders.read(&opened).unwrap().unwrap().data, b"old");
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"new").unwrap();
        assert!(!lender.same(&after, &lender.file(&path)), "deleted and made again");
        assert!(lender.same(&after, &after), "a deleted file is still itself");
        _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_handle_that_saved_by_replacing_its_file_stays_the_same_entry_as_its_path() {
        let base = scratch();
        let path = base.join("picked/poster.psd");
        std::fs::write(&path, b"old").unwrap();
        let lender = Lender::new(&base);
        let target = lender.saved(&path);
        let earlier = lender.file(&path);
        let before = inode(&path);
        lender.folders.write(&target, b"new").unwrap();
        assert_ne!(inode(&path), before, "the save renamed a draft over the file");
        assert!(lender.same(&target, &lender.file(&path)), "the saving handle follows its new file");
        assert!(!lender.same(&target, &earlier), "a handle lent before the save still holds the replaced file");
        _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_file_lent_through_a_symlink_saves_into_its_target() {
        let base = scratch();
        let path = base.join("picked/poster.psd");
        std::fs::write(&path, b"old").unwrap();
        symlink(&path, base.join("link.psd")).unwrap();
        let lender = Lender::new(&base);
        let link = lender.saved(&base.join("link.psd"));
        lender.folders.write(&link, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert!(std::fs::symlink_metadata(base.join("link.psd")).unwrap().file_type().is_symlink());
        assert!(lender.same(&link, &lender.file(&path)));
        _ = std::fs::remove_dir_all(base);
    }

    /// In a session the manager opens what the user picked and hands only descriptors over (`adoptLent`): a file under
    /// the name the manager chose, a folder as a directory descriptor, a save first as a draft beside the file and then,
    /// once the manager renamed it over the file, as the reopened file. Identity is taken from those descriptors.
    struct Session {
        lender: Lender,
        names: AtomicU32,
    }

    impl Session {
        fn new(base: &str) -> Self {
            Self { lender: Lender::new(base), names: AtomicU32::new(1) }
        }

        fn name(&self) -> String {
            match self.names.fetch_add(1, Ordering::Relaxed) {
                1 => "file".to_owned(),
                n => format!("file-{n}"),
            }
        }

        fn lend(&self, path: &str, writable: bool) -> String {
            let file = std::fs::OpenOptions::new().read(true).write(writable).create(writable).truncate(false).open(path).unwrap();
            let lent = LentFile::from_fd(self.name(), String::new(), writable, file.into());
            format!("{LENT_FILE}{}", self.lender.all.lend_file("editor", lent).unwrap())
        }

        fn folder(&self, path: &str) -> String {
            let dir = std::fs::File::open(path).unwrap();
            let root = crate::runtime::LentRoot::from_fd(format!("work-{}", self.names.fetch_add(1, Ordering::Relaxed)), String::new(), false, dir.into());
            format!("{LENT}{}", self.lender.all.lend("editor", root).unwrap())
        }

        fn save(&self, key: &str, path: &str, data: &[u8]) {
            let lent = self.lender.all.lent_file_of("editor", key.strip_prefix(LENT_FILE).unwrap()).unwrap();
            let draft = format!("{path}.draft");
            lent.stage(std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&draft).unwrap());
            self.lender.folders.write(key, data).unwrap();
            std::fs::rename(&draft, path).unwrap();
            lent.reopened(std::fs::OpenOptions::new().read(true).write(true).open(path).unwrap());
        }

        fn same(&self, a: &str, b: &str) -> bool {
            self.lender.same(a, b)
        }
    }

    #[test]
    fn files_a_session_manager_lends_as_descriptors_are_compared_by_the_files_they_reach() {
        let base = scratch();
        let path = base.join("picked/poster.psd");
        std::fs::write(&path, b"old").unwrap();
        std::fs::write(base.join("picked/other.psd"), b"old").unwrap();
        symlink(&path, base.join("link.psd")).unwrap();
        let session = Session::new(&base);
        let opened = session.lend(&path, false);
        let picked = session.lend(&path, true);
        assert_eq!((opened.as_str(), picked.as_str()), ("lent-file:file", "lent-file:file-2"), "two picks under two names, as a manager may lend them");
        assert!(session.same(&opened, &picked), "the same file picked to open and again to save");
        assert!(session.same(&opened, &session.lend(&base.join("link.psd"), false)), "a symlink the manager opened and its target");
        assert!(session.same(&opened, &session.lend(&format!("{base}/picked/../picked/poster.psd"), false)), "a path with ..");
        assert!(!session.same(&opened, &session.lend(&base.join("picked/other.psd"), true)), "another file with the same bytes");
        let folder = session.folder(&base.join("picked"));
        assert!(session.same(&opened, &format!("{folder}/poster.psd")), "a file in a lent folder and the same file lent alone");

        session.save(&picked, &path, b"new");
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert!(session.same(&picked, &session.lend(&path, false)), "the handle that saved follows the file the manager reopened");
        assert!(session.same(&picked, &format!("{folder}/poster.psd")));
        assert!(!session.same(&opened, &picked), "the handle lent before the save still holds the replaced file");
        assert_eq!(session.lender.folders.read(&opened).unwrap().unwrap().data, b"old");
        _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn directories_are_compared_by_identity_and_never_equal_files() {
        let base = scratch();
        let picked = base.join("picked");
        std::fs::create_dir_all(picked.join("sub")).unwrap();
        std::fs::write(picked.join("a.txt"), b"a").unwrap();
        symlink(&picked, base.join("alias")).unwrap();
        let lender = Lender::new(&base);
        let (folder, again, alias) = (lender.folder(&picked), lender.folder(&picked), lender.folder(&base.join("alias")));
        let sub = lender.folder(&picked.join("sub"));
        let dir = |a: &str, b: &str| lender.folders.same(a, b, EntryKind::Directory).unwrap();
        assert!(dir(&folder, &again) && dir(&folder, &alias));
        assert!(dir(&format!("{folder}/sub"), &sub), "a folder lent alone and the same folder inside a lent one");
        assert!(!dir(&folder, &sub));
        assert_eq!(code(lender.folders.same(&folder, &format!("{folder}/a.txt"), EntryKind::Directory)), "EINVAL");
        assert_eq!(code(lender.folders.same(&format!("{folder}/sub"), &format!("{folder}/a.txt"), EntryKind::File)), "EINVAL");
        let file = lender.file(&picked.join("a.txt"));
        assert_eq!(code(lender.folders.same(&file, &file, EntryKind::Directory)), "EINVAL");
        _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn identity_is_asked_only_between_entries_this_app_holds() {
        let base = scratch();
        let path = base.join("picked/poster.psd");
        std::fs::write(&path, b"psd").unwrap();
        let lender = Lender::new(&base);
        let opened = lender.file(&path);
        let theirs = format!("{LENT_FILE}{}", lender.all.lend_file("stranger", LentFile::open(&path, false).unwrap()).unwrap());
        let stranger = PickedFolders::lent_from(Some(lender.all.files(crate::runtime::Files::new(&[], false), "stranger")));
        assert!(stranger.same(&theirs, &theirs, EntryKind::File).unwrap());
        assert_eq!(code(stranger.same(&theirs, &format!("{LENT_FILE}file-2"), EntryKind::File)), "EACCES");
        assert_eq!(code(lender.folders.same(&opened, &path, EntryKind::File)), "EACCES", "a path the app was not lent");
        assert_eq!(code(lender.folders.same(&opened, &format!("{LENT_FILE}gone"), EntryKind::File)), "EACCES");
        assert!(lender.all.unlend("editor", opened.strip_prefix(LENT_FILE).unwrap()));
        assert_eq!(code(lender.folders.same(&opened, &opened, EntryKind::File)), "EACCES", "an entry taken back");
        _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn links_do_not_lead_out() {
        let base = scratch();
        let picked = base.join("picked");
        let folders = PickedFolders::default();
        folders.add(&picked).unwrap();
        symlink(base.join("nowhere"), picked.join("dangling")).unwrap();
        symlink(&base, picked.join("out")).unwrap();
        assert_eq!(folders.child(&picked, "dangling", Some(EntryKind::File)).unwrap(), Some(EntryKind::Symlink));
        assert!(!Path::new(&base.join("nowhere")).exists());
        assert_eq!(folders.child(&picked, "out", None).unwrap(), Some(EntryKind::Symlink));
        assert_eq!(code(folders.entries(&picked.join("out"))), "EINVAL");
        assert_eq!(code(folders.write(&picked.join("out/x"), b"x")), "EINVAL");
        assert!(!Path::new(&base.join("x")).exists());
        _ = std::fs::remove_dir_all(base);
    }
}
