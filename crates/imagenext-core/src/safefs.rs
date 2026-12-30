//! Changing owners and modes without following symbolic links (Unix).
//!
//! Root hands a site's directories to the user that converts (`prepare`, a module's master, the units'
//! `ExecStartPre=+…`, a batch run as root), and the converters fix the modes of files they find. Those trees
//! belong to that user (or to the site's owner): a path-based `chown` / `chmod` there would follow a symbolic
//! link or a hard link they planted (`state/x -> /etc/shadow`) and hand the target over. So everything here
//! works on descriptors:
//!
//! * a directory is opened once and walked with `openat(…, O_NOFOLLOW)`: a link swapped in later is never
//!   followed, and symbolic links found in the tree are skipped;
//! * only directories and regular files with a single link are changed (`fchmod` / `fchown` on the open
//!   descriptor); anything else (links, hard-linked files, FIFOs, sockets, devices) is left alone;
//! * [`open_dir_for_root`] opens the top directory itself: a symbolic link on the way is followed only when
//!   root placed it (root owns the link and the directory holding it, which no one else may write), or when the
//!   directory it leads to belongs to another user than root (who could create anything there anyway).

use std::ffi::{CStr, CString, OsStr};
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::path::{Component, Path};

const MAX_LINKS: u32 = 40;

fn cstr(b: &[u8]) -> io::Result<CString> {
    CString::new(b).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in path"))
}

fn flags(dir: bool) -> libc::c_int {
    libc::O_RDONLY
        | libc::O_NOFOLLOW
        | libc::O_CLOEXEC
        | libc::O_NONBLOCK
        | libc::O_NOCTTY
        | if dir { libc::O_DIRECTORY } else { 0 }
}

/// Opens `path` without following a symbolic link in its last component (`ELOOP` / `EMLINK` if it is one).
pub fn open_nofollow(path: &Path, dir: bool) -> io::Result<File> {
    let c = cstr(path.as_os_str().as_bytes())?;
    // SAFETY: a NUL-terminated path; the descriptor is owned by the File.
    let fd = unsafe { libc::open(c.as_ptr(), flags(dir)) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a fresh descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// Opens `name` in the open directory `dir` without following a symbolic link.
pub fn open_at(dir: &File, name: &CStr, as_dir: bool) -> io::Result<File> {
    // SAFETY: a valid directory descriptor and a NUL-terminated name.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags(as_dir)) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a fresh descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// The error of opening a symbolic link with `O_NOFOLLOW` (`ELOOP`; `EMLINK` on FreeBSD; `ENOTDIR` with
/// `O_DIRECTORY`).
pub fn is_link_error(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(libc::ELOOP) | Some(libc::EMLINK) | Some(libc::ENOTDIR)
    )
}

/// `lstat` of `name` in `dir`.
fn lstat_at(dir: &File, name: &CStr) -> io::Result<libc::stat> {
    // SAFETY: zeroed is a valid `stat`; valid descriptor and name.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstatat(dir.as_raw_fd(), name.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(st)
}

fn read_link_at(dir: &File, name: &CStr) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; 4096];
    // SAFETY: valid descriptor, name and buffer of the given length.
    let n = unsafe { libc::readlinkat(dir.as_raw_fd(), name.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    buf.truncate(n as usize);
    Ok(buf)
}

/// The names in an open directory (without `.` and `..`).
pub fn entries(dir: &File) -> io::Result<Vec<CString>> {
    // SAFETY: fdopendir takes over the duplicate, closedir closes it; readdir's entries are copied before the
    // next call.
    unsafe {
        let fd = libc::dup(dir.as_raw_fd());
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let d = libc::fdopendir(fd);
        if d.is_null() {
            let e = io::Error::last_os_error();
            libc::close(fd);
            return Err(e);
        }
        libc::rewinddir(d);
        let mut out = Vec::new();
        loop {
            let ent = libc::readdir(d);
            if ent.is_null() {
                break;
            }
            let name = CStr::from_ptr((*ent).d_name.as_ptr());
            let b = name.to_bytes();
            if b != b"." && b != b".." {
                out.push(name.to_owned());
            }
        }
        libc::closedir(d);
        Ok(out)
    }
}

fn untrusted(path: &Path, link: &[u8]) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "{}: refusing to follow the symbolic link {:?}, which a user other than root could have placed \
             (it leads to a directory of root's)",
            path.display(),
            String::from_utf8_lossy(link)
        ),
    )
}

/// Opens the directory `path` for root to change it, following a symbolic link on the way only when root
/// placed it, or when the directory holding the target belongs to another user than root (see the module docs).
/// The last component is never a symbolic link of another user's. `path` must be absolute.
pub fn open_dir_for_root(path: &Path) -> io::Result<File> {
    match walk(path, true) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied && e.raw_os_error().is_none() => {
            // A link of another user's: acceptable when the target's directory is not root's.
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                return Err(e);
            };
            let p = walk(parent, false)?;
            if p.metadata()?.uid() == 0 {
                return Err(e);
            }
            open_at(&p, &cstr(name.as_bytes())?, true)
        }
        r => r,
    }
}

/// Opens the file `path` (absolute) for root to append to it, creating it with `mode`. The directory is opened as
/// [`open_dir_for_root`] does. A symbolic link in the file's place is followed only when root placed it (`/dev/stdout`),
/// and a file with several links is refused: the directory's owner could have linked it to a file of root's.
pub fn open_append_for_root(path: &Path, mode: u32) -> io::Result<File> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file path"));
    };
    let dir = open_dir_for_root(parent)?;
    let name = cstr(name.as_bytes())?;
    let flags = libc::O_WRONLY
        | libc::O_APPEND
        | libc::O_CREAT
        | libc::O_NOFOLLOW
        | libc::O_CLOEXEC
        | libc::O_NONBLOCK
        | libc::O_NOCTTY;
    let existed = lstat_at(&dir, &name).ok();
    // SAFETY: a valid directory descriptor and a NUL-terminated name; the mode is passed as open(2) expects.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags, mode as libc::c_uint) };
    if fd < 0 {
        let e = io::Error::last_os_error();
        let Some(st) = existed.filter(|st| st.st_mode & libc::S_IFMT == libc::S_IFLNK) else {
            return Err(e);
        };
        let holder = dir.metadata()?;
        if st.st_uid != 0 || holder.uid() != 0 || holder.mode() & 0o022 != 0 {
            return Err(untrusted(path, &read_link_at(&dir, &name)?));
        }
        return std::fs::OpenOptions::new().append(true).create(true).open(path);
    }
    // SAFETY: a fresh descriptor.
    let f = unsafe { File::from_raw_fd(fd) };
    let md = f.metadata()?;
    if md.is_file() && md.nlink() != 1 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "{}: refusing to write to a file with several hard links",
                path.display()
            ),
        ));
    }
    if existed.is_none() {
        // Whatever the umask.
        let _ = f.set_permissions(std::fs::Permissions::from_mode(mode));
    }
    Ok(f)
}

/// Removes `name` from the open directory (a symbolic link itself, never its target).
pub fn unlink_at(dir: &File, name: &OsStr) -> io::Result<()> {
    let n = cstr(name.as_bytes())?;
    // SAFETY: a valid directory descriptor and a NUL-terminated name.
    match unsafe { libc::unlinkat(dir.as_raw_fd(), n.as_ptr(), 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Renames within the open directory.
pub fn rename_at(dir: &File, from: &OsStr, to: &OsStr) -> io::Result<()> {
    let (a, b) = (cstr(from.as_bytes())?, cstr(to.as_bytes())?);
    // SAFETY: a valid directory descriptor and NUL-terminated names.
    match unsafe { libc::renameat(dir.as_raw_fd(), a.as_ptr(), dir.as_raw_fd(), b.as_ptr()) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Resolves `path` component by component from `/`, holding a descriptor at each step (a component renamed
/// afterwards changes nothing). `strict`: only root's links in root's directories are followed.
fn walk(path: &Path, strict: bool) -> io::Result<File> {
    if !path.is_absolute() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not an absolute path"));
    }
    let mut stack = vec![open_nofollow(Path::new("/"), true)?];
    let mut todo: Vec<Vec<u8>> = components(path.as_os_str().as_bytes());
    todo.reverse();
    let mut links = 0;
    while let Some(c) = todo.pop() {
        match c.as_slice() {
            b"" | b"." => continue,
            b".." => {
                if stack.len() > 1 {
                    stack.pop();
                }
                continue;
            }
            _ => {}
        }
        let name = cstr(&c)?;
        let cur = stack.last().expect("the root stays");
        match open_at(cur, &name, true) {
            Ok(f) => stack.push(f),
            Err(e) if is_link_error(&e) => {
                let st = lstat_at(cur, &name)?;
                if st.st_mode & libc::S_IFMT != libc::S_IFLNK {
                    return Err(e);
                }
                links += 1;
                if links > MAX_LINKS {
                    return Err(io::Error::from_raw_os_error(libc::ELOOP));
                }
                let target = read_link_at(cur, &name)?;
                if strict {
                    let holder = cur.metadata()?;
                    if st.st_uid != 0 || holder.uid() != 0 || holder.mode() & 0o022 != 0 {
                        return Err(untrusted(path, &target));
                    }
                }
                if target.first() == Some(&b'/') {
                    stack.truncate(1);
                }
                let mut more = components(&target);
                more.reverse();
                todo.extend(more);
            }
            Err(e) => return Err(e),
        }
    }
    Ok(stack.pop().expect("the root stays"))
}

fn components(b: &[u8]) -> Vec<Vec<u8>> {
    Path::new(OsStr::from_bytes(b))
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n.as_bytes().to_vec()),
            Component::ParentDir => Some(b"..".to_vec()),
            _ => None,
        })
        .collect()
}

/// What an open entry is, for changing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Dir,
    /// A regular file with one link.
    File,
    /// Anything else: never changed.
    Other,
}

pub fn kind(md: &std::fs::Metadata) -> Kind {
    if md.is_dir() {
        Kind::Dir
    } else if md.is_file() && md.nlink() == 1 {
        Kind::File
    } else {
        Kind::Other
    }
}

/// `fchown`; `None` keeps that id.
pub fn fchown(f: &File, uid: Option<u32>, gid: Option<u32>) -> io::Result<()> {
    // SAFETY: a valid descriptor; u32::MAX (-1) keeps the id.
    if unsafe { libc::fchown(f.as_raw_fd(), uid.unwrap_or(u32::MAX), gid.unwrap_or(u32::MAX)) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `fchmod`, with the setgid / setuid bits best-effort and root's group dance (see [`crate::perms::set_mode`]).
pub fn fchmod(f: &File, mode: u32) -> io::Result<()> {
    let inherited = if crate::perms::is_root() {
        f.metadata()?.gid()
    } else {
        0
    };
    if inherited != 0 {
        fchown(f, None, Some(0))?;
    }
    let r = match f.set_permissions(std::fs::Permissions::from_mode(mode)) {
        Err(e) if mode & 0o6000 != 0 && e.raw_os_error() == Some(libc::EPERM) => {
            f.set_permissions(std::fs::Permissions::from_mode(mode & !0o6000))
        }
        r => r,
    };
    if inherited != 0 {
        fchown(f, None, Some(inherited))?;
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_follows_links_and_dot_dot() {
        let t = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(t.path()).unwrap();
        std::fs::create_dir_all(base.join("a/b")).unwrap();
        std::os::unix::fs::symlink("a/b", base.join("l")).unwrap();
        std::os::unix::fs::symlink(base.join("a"), base.join("abs")).unwrap();
        let want = std::fs::metadata(base.join("a/b")).unwrap().ino();
        for p in ["l", "abs/b", "a/b/../b", "l/../b"] {
            let f = walk(&base.join(p), false).unwrap();
            assert_eq!(f.metadata().unwrap().ino(), want, "{p}");
        }
        // Not root's links (unless the tests run as root): refused when strict.
        if !crate::perms::is_root() {
            let e = walk(&base.join("l"), true).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
            // open_dir_for_root accepts such a link on the way (the target's directory is not root's), never as
            // the last component.
            std::os::unix::fs::symlink(base.join("a"), base.join("l2")).unwrap();
            let f = open_dir_for_root(&base.join("l2/b")).unwrap();
            assert_eq!(f.metadata().unwrap().ino(), want);
            assert!(open_dir_for_root(&base.join("l")).is_err());
        }
    }

    #[test]
    fn the_last_component_is_never_a_link() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("d")).unwrap();
        std::os::unix::fs::symlink(t.path().join("d"), t.path().join("l")).unwrap();
        assert!(is_link_error(&open_nofollow(&t.path().join("l"), true).unwrap_err()));
        let dir = open_nofollow(t.path(), true).unwrap();
        assert!(is_link_error(&open_at(&dir, &cstr(b"l").unwrap(), true).unwrap_err()));
        let mut names: Vec<_> = entries(&dir).unwrap().into_iter().map(|c| c.into_bytes()).collect();
        names.sort();
        assert_eq!(names, vec![b"d".to_vec(), b"l".to_vec()]);
    }

    #[test]
    fn root_appends_to_no_planted_link() {
        use std::io::Write;
        let t = tempfile::tempdir().unwrap();
        let d = std::fs::canonicalize(t.path()).unwrap();
        // Another user's directory (this test's; as root, give it away).
        if crate::perms::is_root() {
            std::os::unix::fs::chown(&d, Some(12345), None).unwrap();
        }
        let log = d.join("a.log");
        for _ in 0..2 {
            open_append_for_root(&log, 0o660).unwrap().write_all(b"x").unwrap();
        }
        assert_eq!(std::fs::read(&log).unwrap(), b"xx");
        assert_eq!(std::fs::metadata(&log).unwrap().mode() & 0o777, 0o660);
        let target = d.join("target");
        std::fs::write(&target, b"root's").unwrap();
        std::os::unix::fs::symlink(&target, d.join("s.log")).unwrap();
        std::os::unix::fs::symlink(d.join("missing"), d.join("m.log")).unwrap();
        std::fs::hard_link(&target, d.join("h.log")).unwrap();
        for n in ["s.log", "m.log", "h.log"] {
            let e = open_append_for_root(&d.join(n), 0o660).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "{n}: {e}");
        }
        assert!(!d.join("missing").exists());
        let dir = open_nofollow(&d, true).unwrap();
        rename_at(&dir, OsStr::new("s.log"), OsStr::new("s.log.1")).unwrap();
        unlink_at(&dir, OsStr::new("s.log.1")).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"root's");
    }

    #[test]
    fn hard_links_are_other() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("f"), b"x").unwrap();
        assert_eq!(kind(&std::fs::metadata(t.path().join("f")).unwrap()), Kind::File);
        std::fs::hard_link(t.path().join("f"), t.path().join("g")).unwrap();
        assert_eq!(kind(&std::fs::metadata(t.path().join("f")).unwrap()), Kind::Other);
        assert_eq!(kind(&std::fs::metadata(t.path()).unwrap()), Kind::Dir);
    }
}
