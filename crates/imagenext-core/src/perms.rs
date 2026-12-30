//! Owners, groups and modes of what image/next writes, and atomic writes.
//!
//! * `cache_dir`: files `file_mode` (`0644`), directories `dir_mode` (`0755`),
//!   plus setgid when `group` is set.
//! * `state_dir`: always files `0660`, directories `2770`, with the same group.
//! * The mode and group are set on the temporary file before the rename, so
//!   the result never depends on the umask.
//! * Windows ignores all of it (files inherit the directory's ACL).

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::config::Config;
use crate::error::{Error, Result};

/// Modes and group for one tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Perms {
    pub file_mode: u32,
    pub dir_mode: u32,
    /// `None`: inherit (setgid parent, or the user's primary group).
    pub gid: Option<u32>,
}

impl Perms {
    /// For `cache_dir`, from `file_mode`, `dir_mode` and `group`.
    pub fn cache(config: &Config) -> Result<Perms> {
        Perms::cache_with(config, &SystemAccounts)
    }

    /// [`Perms::cache`] resolving `group` with `accounts`.
    pub fn cache_with(config: &Config, accounts: &dyn Accounts) -> Result<Perms> {
        let gid = group_id(config, accounts)?;
        Ok(Perms {
            file_mode: config.file_mode.0,
            dir_mode: config.dir_mode.0 | if gid.is_some() { 0o2000 } else { 0 },
            gid,
        })
    }

    /// For `state_dir`: `0660` / `2770` with `group`.
    pub fn state(config: &Config) -> Result<Perms> {
        Perms::state_with(config, &SystemAccounts)
    }

    /// [`Perms::state`] resolving `group` with `accounts`.
    pub fn state_with(config: &Config, accounts: &dyn Accounts) -> Result<Perms> {
        Ok(Perms {
            file_mode: 0o660,
            dir_mode: 0o2770,
            gid: group_id(config, accounts)?,
        })
    }

    /// Whatever the umask gives (tests, or forms that do not care).
    pub fn inherit() -> Perms {
        Perms {
            file_mode: 0o644,
            dir_mode: 0o755,
            gid: None,
        }
    }
}

fn group_id(config: &Config, accounts: &dyn Accounts) -> Result<Option<u32>> {
    match &config.group {
        None => Ok(None),
        Some(_) if cfg!(windows) => Ok(None),
        Some(g) => accounts.group(g).map(Some),
    }
}

/// The system's users and groups, and whether this process runs as root.
/// [`SystemAccounts`] asks the system; tests inject others to plan for the web
/// server's user, a missing group, or a run as root without being root.
pub trait Accounts {
    /// [`lookup_user`]
    fn user(&self, name: &str) -> Result<User>;
    /// [`resolve_group`]
    fn group(&self, name: &str) -> Result<u32>;
    /// [`is_root`]
    fn is_root(&self) -> bool;
}

/// The real accounts of this system.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemAccounts;

impl Accounts for SystemAccounts {
    fn user(&self, name: &str) -> Result<User> {
        lookup_user(name)
    }
    fn group(&self, name: &str) -> Result<u32> {
        resolve_group(name)
    }
    fn is_root(&self) -> bool {
        is_root()
    }
}

/// A group name (or a numeric id) to its id.
#[cfg(unix)]
pub fn resolve_group(name: &str) -> Result<u32> {
    if let Ok(id) = name.parse::<u32>() {
        return Ok(id);
    }
    let c = std::ffi::CString::new(name).map_err(|_| Error::Config(format!("group {name:?} is not a valid name")))?;
    let mut buf = vec![0u8; 16 * 1024];
    let mut grp: libc::group = unsafe { std::mem::zeroed() };
    let mut out: *mut libc::group = std::ptr::null_mut();
    // SAFETY: valid pointers and buffer length.
    let rc = unsafe { libc::getgrnam_r(c.as_ptr(), &mut grp, buf.as_mut_ptr().cast(), buf.len(), &mut out) };
    if rc != 0 || out.is_null() {
        return Err(Error::Config(format!("group {name:?} does not exist")));
    }
    Ok(grp.gr_gid)
}

#[cfg(not(unix))]
pub fn resolve_group(_name: &str) -> Result<u32> {
    Ok(0)
}

/// A user's id and primary group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
}

/// Looks a user up by name (or numeric id).
#[cfg(unix)]
pub fn lookup_user(name: &str) -> Result<User> {
    let mut buf = vec![0u8; 16 * 1024];
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut out: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: valid pointers and buffer length.
    let rc = if let Ok(id) = name.parse::<u32>() {
        unsafe { libc::getpwuid_r(id, &mut pw, buf.as_mut_ptr().cast(), buf.len(), &mut out) }
    } else {
        let c =
            std::ffi::CString::new(name).map_err(|_| Error::Config(format!("user {name:?} is not a valid name")))?;
        unsafe { libc::getpwnam_r(c.as_ptr(), &mut pw, buf.as_mut_ptr().cast(), buf.len(), &mut out) }
    };
    if rc != 0 || out.is_null() {
        return Err(Error::Config(format!("user {name:?} does not exist")));
    }
    Ok(User {
        name: name.to_string(),
        uid: pw.pw_uid,
        gid: pw.pw_gid,
    })
}

#[cfg(not(unix))]
pub fn lookup_user(name: &str) -> Result<User> {
    Ok(User {
        name: name.to_string(),
        uid: 0,
        gid: 0,
    })
}

/// True when running as root (always false on Windows).
pub fn is_root() -> bool {
    #[cfg(unix)]
    {
        // SAFETY: no arguments, cannot fail.
        unsafe { libc::geteuid() == 0 }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Sets mode and group of an open file.
pub fn apply_file(f: &File, mode: u32, gid: Option<u32>) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        use std::os::unix::io::AsRawFd;
        let fchgrp = |g: u32| {
            // SAFETY: a valid descriptor; -1 keeps the owner.
            if unsafe { libc::fchown(f.as_raw_fd(), u32::MAX, g) } != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        };
        // See `set_mode`: root changes the mode while the file has root's group.
        let inherited = if is_root() { f.metadata()?.gid() } else { 0 };
        if inherited != 0 {
            fchgrp(0)?;
        }
        f.set_permissions(std::fs::Permissions::from_mode(mode))?;
        match gid {
            Some(g) => fchgrp(g)?,
            None if inherited != 0 => fchgrp(inherited)?,
            None => {}
        }
    }
    #[cfg(not(unix))]
    let _ = (f, mode, gid);
    Ok(())
}

/// Sets mode and group of a path (owner unchanged): the mode first ([`set_mode`]), then the group
/// (changing a directory's group keeps its setgid bit).
pub fn apply_path(p: &Path, mode: u32, gid: Option<u32>) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        set_mode(p, mode)?;
        if let Some(g) = gid {
            chown(p, None, Some(g))?;
        }
    }
    #[cfg(not(unix))]
    let _ = (p, mode, gid);
    Ok(())
}

/// `chmod`, with the setgid / setuid bits best-effort: where they are refused
/// (`EPERM`, e.g. systemd's `RestrictSUIDSGID=yes` on AlmaLinux 10's
/// httpd.service) the mode is set without them.
///
/// Root changes the mode while the path has root's group, then gives the group back: Linux checks
/// `CAP_FSETID` on any chmod of a file whose group the caller is not in (to drop the setgid bit), and
/// SELinux denies that capability to `httpd_t` (an AVC denial per chmod, and no setgid bit). What root
/// creates inside a setgid directory has that directory's group.
#[cfg(unix)]
pub fn set_mode(p: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let inherited = if is_root() {
        std::fs::symlink_metadata(p)?.gid()
    } else {
        0
    };
    if inherited != 0 {
        chown(p, None, Some(0))?;
    }
    let r = match std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)) {
        Err(e) if mode & 0o6000 != 0 && e.raw_os_error() == Some(libc::EPERM) => {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode & !0o6000))
        }
        r => r,
    };
    if inherited != 0 {
        chown(p, None, Some(inherited))?;
    }
    r
}

/// True when `actual` is `want`, or `want` without the setgid / setuid bits
/// that [`set_mode`] may have had to drop.
pub fn mode_ok(actual: u32, want: u32) -> bool {
    let a = actual & 0o7777;
    a == want || a == want & !0o6000
}

/// `chown` (Unix; a no-op elsewhere). `None` keeps that id.
pub fn chown(p: &Path, uid: Option<u32>, gid: Option<u32>) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(p.as_os_str().as_bytes())
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in path"))?;
        // SAFETY: NUL-terminated path; u32::MAX (-1) keeps the id.
        if unsafe { libc::chown(c.as_ptr(), uid.unwrap_or(u32::MAX), gid.unwrap_or(u32::MAX)) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    #[cfg(not(unix))]
    let _ = (p, uid, gid);
    Ok(())
}

/// When a file's mode or group differs from `perms`, fixes it. True when
/// something changed. (After a change of `file_mode` / `group`, the next run
/// fixes existing files.)
pub fn fix(p: &Path, perms: &Perms, is_dir: bool) -> std::io::Result<bool> {
    #[cfg(unix)]
    {
        // Through a descriptor opened without following a link: a link or a hard link planted in the tree
        // (`x.jpg.webp -> /etc/shadow`) is never changed, even by a converter running as root.
        use std::os::unix::fs::MetadataExt;
        let f = match crate::safefs::open_nofollow(p, is_dir) {
            Ok(f) => f,
            Err(e) if crate::safefs::is_link_error(&e) => return Ok(false),
            Err(e) => return Err(e),
        };
        let md = f.metadata()?;
        let expected = if is_dir {
            crate::safefs::Kind::Dir
        } else {
            crate::safefs::Kind::File
        };
        if crate::safefs::kind(&md) != expected {
            return Ok(false);
        }
        let want = if is_dir { perms.dir_mode } else { perms.file_mode };
        let wrong_mode = md.mode() & 0o7777 != want;
        let wrong_group = perms.gid.is_some_and(|g| md.gid() != g);
        if wrong_mode || wrong_group {
            apply_file(&f, want, perms.gid)?;
            return Ok(true);
        }
        Ok(false)
    }
    #[cfg(not(unix))]
    {
        let _ = (p, perms, is_dir);
        Ok(false)
    }
}

/// Creates `dir` and its missing parents. Each directory created gets
/// `perms.dir_mode` and the group (independent of the umask); existing ones
/// are left alone.
pub fn create_dir_all(dir: &Path, perms: &Perms) -> Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    let mut missing = Vec::new();
    let mut p = dir.to_path_buf();
    while !p.exists() {
        missing.push(p.clone());
        if !p.pop() {
            break;
        }
    }
    for d in missing.into_iter().rev() {
        match std::fs::create_dir(&d) {
            Ok(()) => apply_new_dir(&d, perms).map_err(|e| Error::io(&d, e))?,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(Error::io(&d, e)),
        }
    }
    Ok(())
}

/// Creates an empty file if `p` does not exist (never through a link); an existing one is left alone.
pub fn create_file_nofollow(p: &Path) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC).mode(0o600);
    }
    o.open(p).map(|_| ())
}

fn create_new_nofollow(p: &Path) -> std::io::Result<File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    o.open(p)
}

/// Mode and group of a directory just created, through a descriptor (one swapped for a link meanwhile is refused).
fn apply_new_dir(d: &Path, perms: &Perms) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let f = crate::safefs::open_nofollow(d, true)?;
        apply_file(&f, perms.dir_mode, perms.gid)?;
    }
    #[cfg(not(unix))]
    let _ = (d, perms);
    Ok(())
}

/// How [`write_atomic`] retries a rename that fails because another process
/// holds the target open (Windows: IIS or an antivirus). Elsewhere a rename
/// never fails that way and is not retried.
pub const RENAME_RETRIES: &[Duration] = &[
    Duration::from_millis(100),
    Duration::from_millis(300),
    Duration::from_millis(700),
    Duration::from_millis(1500),
    Duration::from_millis(3000),
];

/// Called before a rename is retried.
pub type RetryHook<'a> = dyn Fn(&std::io::Error, Duration) + 'a;

/// What [`write_atomic`] writes.
pub struct AtomicWrite<'a> {
    pub bytes: &'a [u8],
    pub perms: Perms,
    /// Set as the file's modification time before the rename.
    pub modified: Option<SystemTime>,
    /// Called before each retry of a rename (log `convert.retry`).
    pub on_retry: Option<&'a RetryHook<'a>>,
}

/// Writes to a temporary file in the same directory (`.<name>.<pid>.<n>.tmp`),
/// sets its mode, group and time, then renames it into place. The directory
/// must exist.
pub fn write_atomic(path: &Path, w: AtomicWrite<'_>) -> Result<()> {
    let mut t = TempFile::create(path)?;
    t.write_all(w.bytes)?;
    t.commit(w.perms, w.modified, w.on_retry)
}

/// A temporary file next to `path`, filled in parts (an origin's body as it arrives), then renamed into place
/// by [`TempFile::commit`]. Dropped without a commit, it is removed.
pub struct TempFile {
    path: PathBuf,
    tmp: PathBuf,
    file: Option<File>,
}

impl TempFile {
    /// Creates the temporary file (exclusively, not following a link). The directory must exist.
    pub fn create(path: &Path) -> Result<TempFile> {
        let dir = path.parent().unwrap_or(Path::new("."));
        let tmp = temp_name(dir, path);
        let file = create_new_nofollow(&tmp).map_err(|e| Error::io(&tmp, e))?;
        Ok(TempFile {
            path: path.to_path_buf(),
            tmp,
            file: Some(file),
        })
    }

    pub fn write_all(&mut self, bytes: &[u8]) -> Result<()> {
        let f = self.file.as_mut().expect("open until commit");
        f.write_all(bytes).map_err(|e| Error::io(&self.tmp, e))
    }

    /// True when the file at `path` already holds exactly these bytes (compared in parts, never read whole).
    pub fn same_as_target(&mut self) -> bool {
        use std::io::Read;
        let Some(f) = self.file.as_ref() else { return false };
        let Ok(mut old) = File::open(&self.path) else {
            return false;
        };
        let (Ok(a), Ok(b)) = (f.metadata(), old.metadata()) else {
            return false;
        };
        if a.len() != b.len() {
            return false;
        }
        let Ok(mut new) = File::open(&self.tmp) else {
            return false;
        };
        let (mut x, mut y) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
        loop {
            let n = match new.read(&mut x) {
                Ok(n) => n,
                Err(_) => return false,
            };
            if n == 0 {
                return true;
            }
            if old.read_exact(&mut y[..n]).is_err() || x[..n] != y[..n] {
                return false;
            }
        }
    }

    /// Sets mode, group and time, then renames the file into place (retried on Windows, see [`RENAME_RETRIES`]).
    pub fn commit(
        mut self,
        perms: Perms,
        modified: Option<SystemTime>,
        on_retry: Option<&RetryHook<'_>>,
    ) -> Result<()> {
        let f = self.file.take().expect("open until commit");
        let applied = (|| -> std::io::Result<()> {
            apply_file(&f, perms.file_mode, perms.gid)?;
            if let Some(t) = modified {
                f.set_modified(t)?;
            }
            Ok(())
        })();
        drop(f);
        if let Err(e) = applied {
            return Err(Error::io(&self.tmp, e));
        }
        let mut attempt = 0;
        loop {
            match std::fs::rename(&self.tmp, &self.path) {
                Ok(()) => {
                    self.tmp = PathBuf::new(); // nothing left to remove
                    return Ok(());
                }
                Err(e) if cfg!(windows) && attempt < RENAME_RETRIES.len() && retryable(&e) => {
                    let wait = RENAME_RETRIES[attempt];
                    if let Some(f) = on_retry {
                        f(&e, wait);
                    }
                    std::thread::sleep(wait);
                    attempt += 1;
                }
                Err(e) => return Err(Error::io(&self.path, e)),
            }
        }
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        self.file.take();
        if !self.tmp.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.tmp);
        }
    }
}

fn retryable(e: &std::io::Error) -> bool {
    // ERROR_ACCESS_DENIED (5), ERROR_SHARING_VIOLATION (32), ERROR_LOCK_VIOLATION (33)
    e.kind() == std::io::ErrorKind::PermissionDenied || matches!(e.raw_os_error(), Some(5 | 32 | 33))
}

fn temp_name(dir: &Path, path: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    dir.join(format!(
        ".{}.{}.{n}{nanos}.tmp",
        path.file_name().map(|s| s.to_string_lossy()).unwrap_or_default(),
        std::process::id()
    ))
}

/// True for the temporary files of [`write_atomic`] (skipped by scans).
pub fn is_temp_name(name: &str) -> bool {
    name.starts_with('.') && name.ends_with(".tmp")
}

/// Removes a file; true when it existed.
pub fn remove_file(path: &Path) -> Result<bool> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(Error::io(path, e)),
    }
}

/// Free bytes for unprivileged users on the file system of `path` (or its
/// nearest existing ancestor). `None` when it cannot be read.
pub fn free_space(path: &Path) -> Option<u64> {
    let mut p = path.to_path_buf();
    while !p.exists() {
        if !p.pop() {
            return None;
        }
    }
    free_space_of(&p)
}

#[cfg(unix)]
fn free_space_of(p: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: NUL-terminated path, valid out pointer.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    #[allow(clippy::unnecessary_cast)]
    Some(st.f_bavail as u64 * st.f_frsize as u64)
}

#[cfg(windows)]
fn free_space_of(p: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = p.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut avail: u64 = 0;
    // SAFETY: NUL-terminated path; the other out pointers may be null.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(avail)
}

#[cfg(not(any(unix, windows)))]
fn free_space_of(_p: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_temp_file_is_filled_in_parts_and_compared_without_reading_whole() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.jpg");
        let mut t = TempFile::create(&p).unwrap();
        t.write_all(b"abc").unwrap();
        t.write_all(b"def").unwrap();
        assert!(!t.same_as_target(), "no target yet");
        t.commit(Perms::inherit(), None, None).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"abcdef");
        let mut t = TempFile::create(&p).unwrap();
        t.write_all(b"abcdef").unwrap();
        assert!(t.same_as_target());
        let mut u = TempFile::create(&p).unwrap();
        u.write_all(b"abcdeX").unwrap();
        assert!(!u.same_as_target(), "same length, other bytes");
        drop((t, u));
        let left: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(
            left,
            vec![std::ffi::OsString::from("a.jpg")],
            "dropped temp files are removed"
        );
    }

    #[cfg(unix)]
    #[test]
    fn modes_do_not_depend_on_the_umask() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let perms = Perms {
            file_mode: 0o640,
            dir_mode: 0o2750,
            gid: None,
        };
        let sub = dir.path().join("a/b");
        create_dir_all(&sub, &perms).unwrap();
        assert_eq!(std::fs::metadata(&sub).unwrap().mode() & 0o7777, 0o2750);
        assert_eq!(std::fs::metadata(dir.path().join("a")).unwrap().mode() & 0o7777, 0o2750);
        let f = sub.join("x.webp");
        let t = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        write_atomic(
            &f,
            AtomicWrite {
                bytes: b"abc",
                perms,
                modified: Some(t),
                on_retry: None,
            },
        )
        .unwrap();
        let md = std::fs::metadata(&f).unwrap();
        assert_eq!(md.mode() & 0o777, 0o640);
        assert_eq!(md.modified().unwrap(), t);
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(fix(&f, &perms, false).unwrap());
        assert!(!fix(&f, &perms, false).unwrap());
        assert!(std::fs::read_dir(&sub)
            .unwrap()
            .all(|e| !is_temp_name(&e.unwrap().file_name().to_string_lossy())));
        // The user's own primary group resolves.
        let gid = std::fs::metadata(&f).unwrap().gid();
        let g = Perms {
            gid: Some(gid),
            ..perms
        };
        assert!(!fix(&f, &g, false).unwrap());
    }

    #[test]
    fn free_space_is_known() {
        let dir = tempfile::tempdir().unwrap();
        assert!(free_space(&dir.path().join("not/yet")).unwrap() > 0);
    }

    #[cfg(unix)]
    #[test]
    fn users_and_groups() {
        assert_eq!(lookup_user("0").unwrap().uid, 0);
        assert!(lookup_user("no-such-user-imagenext").is_err());
        assert!(resolve_group("no-such-group-imagenext").is_err());
        assert_eq!(resolve_group("0").unwrap(), 0);
    }

    #[test]
    fn mode_ok_tolerates_only_a_dropped_setgid() {
        assert!(mode_ok(0o2770, 0o2770));
        assert!(mode_ok(0o40770, 0o2770), "file type bits are ignored");
        assert!(mode_ok(0o770, 0o2770), "setgid refused (RestrictSUIDSGID)");
        assert!(mode_ok(0o755, 0o4755));
        assert!(!mode_ok(0o775, 0o2770));
        assert!(!mode_ok(0o2770, 0o770), "an extra setgid is wrong");
    }

    #[test]
    fn temp_names_and_removal() {
        let dir = tempfile::tempdir().unwrap();
        let t = temp_name(dir.path(), &dir.path().join("a.jpg.webp"));
        let name = t.file_name().unwrap().to_string_lossy().into_owned();
        assert!(is_temp_name(&name) && name.starts_with(".a.jpg.webp."), "{name}");
        assert_ne!(t, temp_name(dir.path(), &dir.path().join("a.jpg.webp")), "unique");
        assert!(!is_temp_name("a.tmp") && !is_temp_name(".htaccess"));
        let f = dir.path().join("x");
        std::fs::write(&f, b"1").unwrap();
        assert!(remove_file(&f).unwrap());
        assert!(!remove_file(&f).unwrap());
    }

    #[test]
    fn a_failed_atomic_write_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let w = || AtomicWrite {
            bytes: b"abc",
            perms: Perms::inherit(),
            modified: None,
            on_retry: None,
        };
        assert!(matches!(
            write_atomic(&dir.path().join("no/x.webp"), w()),
            Err(Error::Io { .. })
        ));
        // The target is a directory: the rename fails and the temporary file goes.
        let target = dir.path().join("taken");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("inside"), b"").unwrap();
        assert!(write_atomic(&target, w()).is_err());
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, vec!["taken".to_string()]);
        // Replacing an existing file works.
        let f = dir.path().join("f");
        std::fs::write(&f, b"old").unwrap();
        write_atomic(&f, w()).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"abc");
    }

    #[cfg(unix)]
    #[test]
    fn fix_handles_directories_and_existing_trees() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let p = Perms {
            file_mode: 0o640,
            dir_mode: 0o750,
            gid: None,
        };
        let d = dir.path().join("d");
        create_dir_all(&d, &p).unwrap();
        // Existing directories are left alone.
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
        create_dir_all(&d, &p).unwrap();
        create_dir_all(&d.join("e"), &p).unwrap();
        assert_eq!(std::fs::metadata(&d).unwrap().mode() & 0o7777, 0o700);
        assert_eq!(std::fs::metadata(d.join("e")).unwrap().mode() & 0o7777, 0o750);
        assert!(fix(&d, &p, true).unwrap());
        assert_eq!(std::fs::metadata(&d).unwrap().mode() & 0o7777, 0o750);
        assert!(!fix(&d, &p, true).unwrap());
        assert!(fix(&dir.path().join("missing"), &p, false).is_err());
        // A file where a directory should be.
        std::fs::write(dir.path().join("file"), b"").unwrap();
        assert!(create_dir_all(&dir.path().join("file/sub"), &p).is_err());
        // apply_file on an open file.
        let f = std::fs::File::create(dir.path().join("g")).unwrap();
        apply_file(&f, 0o604, None).unwrap();
        assert_eq!(f.metadata().unwrap().mode() & 0o777, 0o604);
        assert!(chown(Path::new("a\0b"), None, None).is_err());
    }
}
