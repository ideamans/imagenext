//! Can user X read / write a path? Evaluated from the modes, owners and the
//! user's groups (the checks of `service install`, run as root).

use std::os::unix::fs::MetadataExt;
use std::path::Path;

use imagenext_core::perms::User;

/// The user's groups (primary and supplementary).
pub fn groups_of(user: &User) -> Vec<u32> {
    let Ok(name) = std::ffi::CString::new(user.name.clone()) else {
        return vec![user.gid];
    };
    let mut n: libc::c_int = 64;
    loop {
        #[cfg(target_os = "macos")]
        let mut buf = vec![0 as libc::c_int; n as usize];
        #[cfg(not(target_os = "macos"))]
        let mut buf = vec![0 as libc::gid_t; n as usize];
        // SAFETY: buffer of n entries; n is updated with the needed size.
        let rc = unsafe { libc::getgrouplist(name.as_ptr(), user.gid as _, buf.as_mut_ptr(), &mut n) };
        if rc >= 0 {
            buf.truncate(n as usize);
            #[allow(clippy::unnecessary_cast)] // gid_t is u32 on Linux, i32 on macOS
            return buf.into_iter().map(|g| g as u32).collect();
        }
        if n > 65536 {
            return vec![user.gid];
        }
        n *= 2;
    }
}

#[derive(Clone, Copy)]
pub enum Need {
    Read,
    Write,
}

fn has(md: &std::fs::Metadata, user: &User, groups: &[u32], bits: u32) -> bool {
    if user.uid == 0 {
        return true;
    }
    let mode = md.mode();
    let shift = if md.uid() == user.uid {
        6
    } else if groups.contains(&md.gid()) {
        3
    } else {
        0
    };
    (mode >> shift) & bits == bits
}

/// True when `user` can reach `path` (execute on every parent directory) and
/// read it (a directory: read and execute) or write it.
pub fn can(user: &User, path: &Path, need: Need) -> bool {
    let groups = groups_of(user);
    let mut ancestors: Vec<&Path> = path.ancestors().skip(1).collect();
    ancestors.reverse();
    for a in ancestors {
        if a.as_os_str().is_empty() {
            continue;
        }
        match std::fs::metadata(a) {
            Ok(md) if has(&md, user, &groups, 0o1) => {}
            _ => return false,
        }
    }
    let Ok(md) = std::fs::metadata(path) else {
        return false;
    };
    let bits = match (need, md.is_dir()) {
        (Need::Read, true) => 0o5,
        (Need::Read, false) => 0o4,
        (Need::Write, true) => 0o3,
        (Need::Write, false) => 0o2,
    };
    has(&md, user, &groups, bits)
}

/// The group name of a gid (for `Group=`).
pub fn group_name(gid: u32) -> String {
    // SAFETY: getgrgid returns a pointer into static storage or null.
    unsafe {
        let g = libc::getgrgid(gid as libc::gid_t);
        if g.is_null() || (*g).gr_name.is_null() {
            return gid.to_string();
        }
        std::ffi::CStr::from_ptr((*g).gr_name).to_string_lossy().into_owned()
    }
}

/// The site's directories: each exists and belongs to `user`, or can be
/// created (by root).
pub fn site_dirs_ok(dirs: &[std::path::PathBuf], user: &User) -> Result<(), String> {
    for d in dirs {
        if let Ok(md) = std::fs::metadata(d) {
            if md.uid() != user.uid && !can(user, d, Need::Write) {
                return Err(format!("{} exists and {} cannot write it", d.display(), user.name));
            }
        }
    }
    Ok(())
}
