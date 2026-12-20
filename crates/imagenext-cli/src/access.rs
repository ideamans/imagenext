//! Whether another user (the service user, the web server's user) can read
//! or write a path, from the modes, owners and the user's groups. ACLs are
//! not consulted. On Windows every check passes (files inherit the ACL of
//! their directory; `check` says so).

use std::path::{Path, PathBuf};

/// A user with every group it belongs to.
#[derive(Debug, Clone)]
pub struct Account {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub groups: Vec<u32>,
}

impl Account {
    pub fn lookup(name: &str) -> Result<Account, String> {
        let u = imagenext_core::perms::lookup_user(name).map_err(|e| e.to_string())?;
        let groups = group_list(&u.name, u.gid);
        Ok(Account {
            name: name.to_string(),
            uid: u.uid,
            gid: u.gid,
            groups,
        })
    }

    /// The running user.
    pub fn current() -> Account {
        #[cfg(unix)]
        {
            let uid = unsafe { libc::geteuid() };
            if let Ok(u) = imagenext_core::perms::lookup_user(&uid.to_string()) {
                let name = user_name(uid).unwrap_or_else(|| uid.to_string());
                let groups = group_list(&name, u.gid);
                return Account {
                    name,
                    uid,
                    gid: u.gid,
                    groups,
                };
            }
            Account {
                name: uid.to_string(),
                uid,
                gid: unsafe { libc::getegid() },
                groups: vec![],
            }
        }
        #[cfg(not(unix))]
        Account {
            name: std::env::var("USERNAME").unwrap_or_default(),
            uid: 0,
            gid: 0,
            groups: vec![],
        }
    }

    pub fn in_group(&self, gid: u32) -> bool {
        self.gid == gid || self.groups.contains(&gid)
    }
}

#[cfg(unix)]
fn group_list(name: &str, gid: u32) -> Vec<u32> {
    let Ok(c) = std::ffi::CString::new(name) else {
        return vec![gid];
    };
    let mut n: libc::c_int = 256;
    #[cfg(target_os = "macos")]
    {
        let mut buf = vec![0 as libc::c_int; n as usize];
        unsafe { libc::getgrouplist(c.as_ptr(), gid as libc::c_int, buf.as_mut_ptr(), &mut n) };
        buf.truncate(n.max(0) as usize);
        #[allow(clippy::unnecessary_cast)] // gid_t is u32 on Linux, i32 on macOS
        buf.into_iter().map(|g| g as u32).collect()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut buf = vec![0 as libc::gid_t; n as usize];
        unsafe { libc::getgrouplist(c.as_ptr(), gid as libc::gid_t, buf.as_mut_ptr(), &mut n) };
        buf.truncate(n.max(0) as usize);
        #[allow(clippy::unnecessary_cast)] // gid_t is u32 on Linux, i32 on macOS
        buf.into_iter().map(|g| g as u32).collect()
    }
}

#[cfg(not(unix))]
fn group_list(_name: &str, gid: u32) -> Vec<u32> {
    vec![gid]
}

/// The name of a user id.
#[cfg(unix)]
pub fn user_name(uid: u32) -> Option<String> {
    let mut buf = vec![0u8; 16 * 1024];
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut out: *mut libc::passwd = std::ptr::null_mut();
    let rc = unsafe { libc::getpwuid_r(uid, &mut pw, buf.as_mut_ptr().cast(), buf.len(), &mut out) };
    if rc != 0 || out.is_null() {
        return None;
    }
    Some(
        unsafe { std::ffi::CStr::from_ptr(pw.pw_name) }
            .to_string_lossy()
            .into_owned(),
    )
}

/// The name of a group id.
#[cfg(unix)]
pub fn group_name(gid: u32) -> Option<String> {
    let mut buf = vec![0u8; 16 * 1024];
    let mut gr: libc::group = unsafe { std::mem::zeroed() };
    let mut out: *mut libc::group = std::ptr::null_mut();
    let rc = unsafe { libc::getgrgid_r(gid, &mut gr, buf.as_mut_ptr().cast(), buf.len(), &mut out) };
    if rc != 0 || out.is_null() {
        return None;
    }
    Some(
        unsafe { std::ffi::CStr::from_ptr(gr.gr_name) }
            .to_string_lossy()
            .into_owned(),
    )
}

#[cfg(not(unix))]
pub fn user_name(_uid: u32) -> Option<String> {
    None
}

#[cfg(not(unix))]
pub fn group_name(_gid: u32) -> Option<String> {
    None
}

/// The primary group name of a user (`www-data`), or the user name.
pub fn primary_group(user: &str) -> String {
    Account::lookup(user)
        .ok()
        .and_then(|a| group_name(a.gid))
        .unwrap_or_else(|| user.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    Read,
    Write,
}

/// The nearest existing ancestor of `p` (itself if it exists).
pub fn existing(p: &Path) -> PathBuf {
    let mut q = p.to_path_buf();
    while !q.exists() {
        if !q.pop() {
            return PathBuf::from("/");
        }
    }
    q
}

/// `Ok` when `who` can read (or write) `path`. A path that does not exist yet
/// counts as writable when it could be created: its nearest existing
/// ancestor is writable.
#[cfg(unix)]
pub fn can(who: &Account, path: &Path, want: Want) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    if who.uid == 0 {
        return Ok(());
    }
    let target = existing(path);
    if target != path && want == Want::Read {
        return Err(format!("{} does not exist", path.display()));
    }
    let bits = |md: &std::fs::Metadata| -> u32 {
        let m = md.mode();
        if md.uid() == who.uid {
            (m >> 6) & 7
        } else if who.in_group(md.gid()) {
            (m >> 3) & 7
        } else {
            m & 7
        }
    };
    // Every directory on the way needs x.
    let mut anc = target.clone();
    let mut chain = Vec::new();
    while anc.pop() {
        chain.push(anc.clone());
    }
    for d in chain.iter().rev() {
        if let Ok(md) = std::fs::metadata(d) {
            if bits(&md) & 1 == 0 {
                return Err(format!("{} cannot enter {}", who.name, d.display()));
            }
        }
    }
    let md = std::fs::metadata(&target).map_err(|e| format!("{}: {e}", target.display()))?;
    let b = bits(&md);
    let need = match (want, md.is_dir(), target != path) {
        (Want::Read, true, _) => 4 | 1,
        (Want::Read, false, _) => 4,
        (Want::Write, true, _) => 2 | 1,
        (Want::Write, false, _) => 2,
    };
    if b & need == need {
        Ok(())
    } else {
        let what = match want {
            Want::Read => "read",
            Want::Write if target != path => "create",
            Want::Write => "write",
        };
        if target != path {
            Err(format!(
                "{} cannot {what} {} ({} is not writable for it)",
                who.name,
                path.display(),
                target.display()
            ))
        } else {
            Err(format!("{} cannot {what} {}", who.name, path.display()))
        }
    }
}

#[cfg(not(unix))]
pub fn can(_who: &Account, _path: &Path, _want: Want) -> Result<(), String> {
    Ok(())
}
