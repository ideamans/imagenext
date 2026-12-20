//! Which file system a path is on. image/next targets a single server with a
//! local file system: LMDB breaks on NFS / SMB / EFS, so the cache must not
//! live there. `check_local` turns that into an error before anything runs.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// The kind of file system, with its name (`ext4`, `apfs`, `nfs`, ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsKind {
    Local(String),
    Network(String),
    Unknown(String),
}

/// The nearest existing ancestor (the cache directory may not exist yet).
fn existing(path: &Path) -> PathBuf {
    let mut p = path.to_path_buf();
    while !p.exists() {
        if !p.pop() {
            return PathBuf::from(".");
        }
    }
    p
}

/// Errors when `path` is on a network file system.
pub fn check_local(path: &Path) -> Result<FsKind> {
    match filesystem(path) {
        FsKind::Network(name) => Err(Error::UnsupportedFileSystem(format!(
            "{} is on a network file system ({name}). image/next keeps its metadata in LMDB, \
             which needs a local file system; use a local cache directory",
            path.display()
        ))),
        other => Ok(other),
    }
}

#[cfg(target_os = "linux")]
pub fn filesystem(path: &Path) -> FsKind {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let p = existing(path);
    let Ok(c) = CString::new(p.as_os_str().as_bytes()) else {
        return FsKind::Unknown("path".into());
    };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: c is NUL-terminated, st is a valid out pointer.
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return FsKind::Unknown("statfs failed".into());
    }
    // f_type is i64 on x86_64 glibc and i32 / u32 elsewhere
    #[allow(clippy::unnecessary_cast)]
    let magic = st.f_type as i64 as u32;
    let network = [
        (0x6969, "nfs"),
        (0x517B, "smb"),
        (0xFE53_4D42, "smb2"),
        (0xFF53_4D42, "cifs"),
        (0x5346_414F, "afs"),
        (0x7375_7245, "coda"),
        (0x00C3_6400, "ceph"),
        (0x0116_1970, "gfs2"),
        (0x7461_636F, "ocfs2"),
        (0x0BD0_0BD0, "lustre"),
        (0x0102_1997, "9p"),
    ];
    if let Some((_, name)) = network.iter().find(|(m, _)| *m == magic) {
        return FsKind::Network((*name).into());
    }
    if magic == 0x6573_5546 {
        // FUSE can be anything (sshfs, s3fs, but also local overlays).
        return FsKind::Unknown("fuse".into());
    }
    FsKind::Local(format!("0x{magic:x}"))
}

#[cfg(any(
    target_os = "macos",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd"
))]
pub fn filesystem(path: &Path) -> FsKind {
    use std::ffi::{CStr, CString};
    use std::os::unix::ffi::OsStrExt;
    let p = existing(path);
    let Ok(c) = CString::new(p.as_os_str().as_bytes()) else {
        return FsKind::Unknown("path".into());
    };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: c is NUL-terminated, st is a valid out pointer.
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return FsKind::Unknown("statfs failed".into());
    }
    // SAFETY: f_fstypename is a NUL-terminated C string filled by the kernel.
    let name = unsafe { CStr::from_ptr(st.f_fstypename.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    let network = ["nfs", "smbfs", "afpfs", "webdav", "cifs", "ftp", "9p", "fusefs.sshfs"];
    if network.iter().any(|n| name == *n || name.starts_with(&format!("{n}."))) {
        FsKind::Network(name)
    } else if name.starts_with("fusefs") || name == "macfuse" {
        FsKind::Unknown(name)
    } else {
        FsKind::Local(name)
    }
}

#[cfg(windows)]
pub fn filesystem(path: &Path) -> FsKind {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumePathNameW};
    let p = existing(path);
    let wide: Vec<u16> = p.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut root = vec![0u16; 1024];
    // SAFETY: buffers are valid and NUL-terminated as the API requires.
    let ok = unsafe { GetVolumePathNameW(wide.as_ptr(), root.as_mut_ptr(), root.len() as u32) };
    if ok == 0 {
        return FsKind::Unknown("GetVolumePathNameW failed".into());
    }
    // SAFETY: root is NUL-terminated.
    match unsafe { GetDriveTypeW(root.as_ptr()) } {
        4 => FsKind::Network("remote".into()), // DRIVE_REMOTE
        3 => FsKind::Local("fixed".into()),    // DRIVE_FIXED
        2 => FsKind::Local("removable".into()),
        6 => FsKind::Local("ramdisk".into()),
        n => FsKind::Unknown(format!("drive type {n}")),
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    windows
)))]
pub fn filesystem(_path: &Path) -> FsKind {
    FsKind::Unknown("unsupported platform".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_dir_is_local() {
        let dir = tempfile::tempdir().unwrap();
        let kind = filesystem(&dir.path().join("not/yet/created"));
        assert!(matches!(kind, FsKind::Local(_)), "{kind:?}");
        assert!(check_local(dir.path()).is_ok());
    }
}
