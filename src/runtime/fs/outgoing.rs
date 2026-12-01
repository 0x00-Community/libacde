use super::beneath::{self, Dir};
use super::workspace::{FinderRoot, WorkspaceFs};
use crate::runtime::failure::{Failure, Outcome};
use std::fs::File;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const PIECE: usize = 1024 * 1024;

pub struct Outgoing {
    name: String,
    source: Source,
}

enum Source {
    File(Arc<File>),
    Folder(Dir),
    Bytes(Arc<[u8]>),
}

impl std::fmt::Debug for Outgoing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self.source {
            Source::File(_) => "file",
            Source::Folder(_) => "folder",
            Source::Bytes(_) => "bytes",
        };
        f.debug_struct("Outgoing").field("name", &self.name).field("kind", &kind).finish()
    }
}

impl Outgoing {
    pub fn bytes(name: &str, data: impl Into<Arc<[u8]>>) -> Self {
        Self { name: Self::plain_name(name), source: Source::Bytes(data.into()) }
    }

    pub(crate) fn file(name: &str, file: Arc<File>) -> Self {
        Self { name: Self::plain_name(name), source: Source::File(file) }
    }

    pub(crate) fn beneath(root: &FinderRoot, relative: &str) -> Outcome<Self> {
        let relative = WorkspaceFs::inner(relative)?;
        if relative.is_empty() {
            return Ok(Self { name: Self::plain_name(root.name()), source: Source::Folder(root.open()?) });
        }
        let (parent, name) = WorkspaceFs::parent(root, &relative)?;
        let kind = parent.symlink_metadata(&name)?.file_type();
        let source = if kind.is_symlink() {
            return Err(Failure::invalid("links are not given out"));
        } else if kind.is_dir() {
            Source::Folder(beneath::open_dir(&parent, &name)?)
        } else if kind.is_file() {
            Source::File(Arc::new(beneath::read(&parent, &name, true)?))
        } else {
            return Err(Failure::invalid("not a regular file or folder"));
        };
        Ok(Self { name: Self::plain_name(&name), source })
    }

    pub fn plain_name(name: &str) -> String {
        let name: String = name.chars().map(|c| if c == '/' || c == '\\' || c.is_control() { '_' } else { c }).collect();
        match name.trim() {
            "" | "." | ".." => "file".to_owned(),
            _ => name,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn made_by_page(&self) -> bool {
        matches!(self.source, Source::Bytes(_))
    }

    pub fn is_folder(&self) -> bool {
        matches!(self.source, Source::Folder(_))
    }

    pub fn location(&self) -> Option<PathBuf> {
        match &self.source {
            Source::File(file) => location_of(file.as_ref()),
            Source::Folder(dir) => location_of(dir),
            Source::Bytes(_) => None,
        }
    }

    pub fn write_to(&self, target: &Path) -> io::Result<()> {
        let invalid = |what: &str| io::Error::new(ErrorKind::InvalidInput, format!("{}: {what}", target.display()));
        let parent = target.parent().filter(|parent| !parent.as_os_str().is_empty()).ok_or_else(|| invalid("no folder to write into"))?;
        let name = target.file_name().ok_or_else(|| invalid("no name to write"))?;
        let into = Dir::open_ambient_dir(parent, cap_std::ambient_authority())?;
        match &self.source {
            Source::Bytes(data) => {
                let mut out = beneath::create_new(&into, name)?;
                out.write_all(data)?;
                out.sync_all()
            }
            Source::File(file) => {
                let mut out = beneath::create_new(&into, name)?;
                if let Err(error) = copy_from(file, &mut out) {
                    drop(out);
                    _ = into.remove_file(name);
                    return Err(error);
                }
                beneath::keep_quarantine(file.as_ref(), &out);
                out.sync_all()
            }
            Source::Folder(dir) => {
                super::copy::scan(dir, &self.name).map_err(failed)?;
                into.create_dir(name)?;
                let copied = into.open_dir(name).map_err(Failure::from).and_then(|made| {
                    beneath::keep_quarantine(dir, &made);
                    super::copy::tree(dir, &made, beneath::identity(&made)?)
                });
                if let Err(failure) = copied {
                    _ = into.remove_dir_all(name);
                    return Err(failed(failure));
                }
                Ok(())
            }
        }
    }
}

fn failed(failure: Failure) -> io::Error {
    io::Error::other(failure.message)
}

fn copy_from(file: &File, out: &mut File) -> io::Result<()> {
    let mut piece = vec![0; PIECE];
    let mut at = 0;
    loop {
        let read = match super::access::lent::read_at(file, &mut piece, at) {
            Ok(0) => return Ok(()),
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        out.write_all(&piece[..read])?;
        at += read as u64;
    }
}

#[cfg(target_vendor = "apple")]
fn location_of(fd: impl std::os::fd::AsFd) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let path = rustix::fs::getpath(fd).ok()?;
    Some(PathBuf::from(std::ffi::OsString::from_vec(path.into_bytes())))
}

#[cfg(target_os = "linux")]
fn location_of(fd: impl std::os::fd::AsFd) -> Option<PathBuf> {
    use std::os::fd::AsRawFd;
    let path = std::fs::read_link(format!("/proc/self/fd/{}", fd.as_fd().as_raw_fd())).ok()?;
    path.is_absolute().then_some(path)
}

#[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
fn location_of<T>(_: T) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::fs::{Files, FsCall, FsError, FsReply, Workspace};

    struct Home(PathBuf);

    impl Home {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("acde-outgoing-{name}-{}", std::process::id()));
            _ = std::fs::remove_dir_all(&dir);
            for place in ["Desktop", "Documents", "Downloads", "Elsewhere"] {
                std::fs::create_dir_all(dir.join(place)).unwrap();
            }
            Self(dir)
        }

        fn files(&self) -> Workspace {
            let places = vec!["documents".to_owned(), "downloads".to_owned()];
            Workspace::at(&self.0.to_string_lossy()).files(Files::new(&places, true), "files")
        }

        fn path(&self, relative: &str) -> PathBuf {
            self.0.join(relative)
        }

        fn export(&self, workspace: &Workspace, relative: &str) -> Result<Outgoing, FsError> {
            let path = self.path(relative).to_string_lossy().into_owned();
            match workspace.call(FsCall::Export { path })? {
                FsReply::Export(outgoing) => Ok(outgoing),
                _ => panic!("export answers with what it gives out"),
            }
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn real(path: &Path) -> PathBuf {
        std::fs::canonicalize(path).unwrap()
    }

    #[test]
    fn a_file_in_a_place_is_given_out_and_written_where_it_is_dropped() {
        let home = Home::new("file");
        std::fs::write(home.path("Documents/报告 1.txt"), b"report").unwrap();
        let outgoing = home.export(&home.files(), "Documents/报告 1.txt").unwrap();
        assert_eq!((outgoing.name(), outgoing.is_folder()), ("报告 1.txt", false));
        assert_eq!(outgoing.location().map(|path| real(&path)), Some(real(&home.path("Documents/报告 1.txt"))));
        let target = home.path("Desktop/copied.txt");
        outgoing.write_to(&target).unwrap();
        outgoing.write_to(&home.path("Desktop/again.txt")).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"report");
        assert_eq!(std::fs::read(home.path("Desktop/again.txt")).unwrap(), b"report");
        assert_eq!(outgoing.write_to(&target).unwrap_err().kind(), ErrorKind::AlreadyExists);
    }

    #[test]
    fn a_folder_is_written_as_a_copy_of_its_tree() {
        let home = Home::new("folder");
        std::fs::create_dir_all(home.path("Documents/trip/photos")).unwrap();
        std::fs::write(home.path("Documents/trip/plan.md"), b"go").unwrap();
        std::fs::write(home.path("Documents/trip/photos/a.png"), b"png").unwrap();
        let outgoing = home.export(&home.files(), "Documents/trip").unwrap();
        assert!(outgoing.is_folder());
        assert_eq!(outgoing.location().map(|path| real(&path)), Some(real(&home.path("Documents/trip"))));
        outgoing.write_to(&home.path("Desktop/trip")).unwrap();
        assert_eq!(std::fs::read(home.path("Desktop/trip/plan.md")).unwrap(), b"go");
        assert_eq!(std::fs::read(home.path("Desktop/trip/photos/a.png")).unwrap(), b"png");
    }

    #[test]
    fn a_path_outside_the_places_of_the_web_is_not_given_out() {
        let home = Home::new("outside");
        std::fs::write(home.path("Elsewhere/secret.txt"), b"no").unwrap();
        std::fs::write(home.path("Desktop/not-granted.txt"), b"no").unwrap();
        let workspace = home.files();
        assert_eq!(home.export(&workspace, "Elsewhere/secret.txt").unwrap_err().status, 403);
        assert_eq!(home.export(&workspace, "Desktop/not-granted.txt").unwrap_err().status, 403);
        assert!(home.export(&workspace, "Documents/../Elsewhere/secret.txt").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_that_lead_out_of_a_place_give_nothing_out() {
        let home = Home::new("links");
        std::fs::write(home.path("Elsewhere/secret.txt"), b"no").unwrap();
        std::fs::create_dir_all(home.path("Elsewhere/dir")).unwrap();
        std::os::unix::fs::symlink(home.path("Elsewhere/secret.txt"), home.path("Documents/link.txt")).unwrap();
        std::os::unix::fs::symlink(home.path("Elsewhere/dir"), home.path("Documents/away")).unwrap();
        std::fs::write(home.path("Elsewhere/dir/inner.txt"), b"no").unwrap();
        let workspace = home.files();
        assert!(home.export(&workspace, "Documents/link.txt").is_err());
        assert!(home.export(&workspace, "Documents/away").is_err());
        assert!(home.export(&workspace, "Documents/away/inner.txt").is_err());
        std::fs::create_dir_all(home.path("Documents/mixed")).unwrap();
        std::os::unix::fs::symlink(home.path("Elsewhere/secret.txt"), home.path("Documents/mixed/link.txt")).unwrap();
        let folder = home.export(&workspace, "Documents/mixed").unwrap();
        assert!(folder.write_to(&home.path("Desktop/mixed")).is_err());
        assert!(!home.path("Desktop/mixed").exists());
    }

    #[test]
    fn files_and_folders_lent_to_the_web_go_out_by_their_key_and_nothing_else_does() {
        let home = Home::new("lent");
        std::fs::write(home.path("Elsewhere/dropped.txt"), b"dropped").unwrap();
        std::fs::create_dir_all(home.path("Elsewhere/dir/sub")).unwrap();
        std::fs::write(home.path("Elsewhere/dir/sub/x.txt"), b"x").unwrap();
        let workspace = Workspace::at(&home.0.to_string_lossy()).scoped(Some(Vec::new()), Some("viewer"));
        let picked = crate::runtime::PickedFolders::lent_from(Some(workspace));
        let paths = ["Elsewhere/dropped.txt", "Elsewhere/dir"].map(|p| home.path(p).to_string_lossy().into_owned());
        let lent = picked.lend_dropped(&paths);
        let [file, folder] = [&lent[0].name, &lent[1].name];
        let given = picked.export(&format!("lent-file:{file}")).unwrap();
        assert_eq!(given.name(), "dropped.txt");
        given.write_to(&home.path("Desktop/out.txt")).unwrap();
        assert_eq!(std::fs::read(home.path("Desktop/out.txt")).unwrap(), b"dropped");
        assert!(picked.export(&format!("lent:{folder}")).unwrap().is_folder());
        assert_eq!(picked.export(&format!("lent:{folder}/sub/x.txt")).unwrap().name(), "x.txt");
        assert_eq!(picked.export("lent-file:not-lent").unwrap_err().status, 403);
        assert_eq!(picked.export("lent:not-lent/x").unwrap_err().status, 403);
        assert_eq!(picked.export(&home.path("Elsewhere/dropped.txt").to_string_lossy()).unwrap_err().status, 403);
        assert!(picked.export(&format!("lent:{folder}/../dropped.txt")).is_err());
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn a_copy_keeps_the_quarantine_of_a_download_and_marks_nothing_else() {
        let home = Home::new("quarantine");
        let mark = |path: &Path| std::process::Command::new("xattr").args(["-p", "com.apple.quarantine"]).arg(path).output().unwrap();
        std::fs::create_dir_all(home.path("Documents/got/inner")).unwrap();
        std::fs::write(home.path("Documents/got/inner/run.command"), b"echo").unwrap();
        std::fs::write(home.path("Documents/mine.txt"), b"mine").unwrap();
        let value = "0083;6560a2b0;Safari;";
        for path in ["Documents/got", "Documents/got/inner/run.command"] {
            let set = std::process::Command::new("xattr").args(["-w", "com.apple.quarantine", value]).arg(home.path(path)).status().unwrap();
            assert!(set.success());
        }
        let workspace = home.files();
        home.export(&workspace, "Documents/got").unwrap().write_to(&home.path("Desktop/got")).unwrap();
        home.export(&workspace, "Documents/got/inner/run.command").unwrap().write_to(&home.path("Desktop/run.command")).unwrap();
        home.export(&workspace, "Documents/mine.txt").unwrap().write_to(&home.path("Desktop/mine.txt")).unwrap();
        for copy in ["Desktop/got", "Desktop/got/inner/run.command", "Desktop/run.command"] {
            assert_eq!(String::from_utf8_lossy(&mark(&home.path(copy)).stdout).trim(), value, "{copy}");
        }
        assert!(!mark(&home.path("Desktop/got/inner")).status.success(), "nothing is added where the source had none");
        assert!(!mark(&home.path("Desktop/mine.txt")).status.success());
        assert!(Outgoing::bytes("x", vec![1]).made_by_page() && !home.export(&workspace, "Documents/mine.txt").unwrap().made_by_page());
    }

    #[test]
    fn bytes_get_a_name_that_stays_one_name() {
        let home = Home::new("bytes");
        let outgoing = Outgoing::bytes("../a/b.txt", b"made".to_vec());
        assert_eq!((outgoing.name(), outgoing.location()), (".._a_b.txt", None));
        assert_eq!(Outgoing::plain_name(".."), "file");
        outgoing.write_to(&home.path("Desktop").join(outgoing.name())).unwrap();
        assert_eq!(std::fs::read(home.path("Desktop/.._a_b.txt")).unwrap(), b"made");
    }
}
