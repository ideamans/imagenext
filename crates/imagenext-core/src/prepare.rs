//! Creating a site's directories with root privileges and handing them to the
//! user that converts (`imagenext-watch prepare`, `imagenext-server prepare`,
//! the units' `ExecStartPre=+…`, rc.d scripts, `service install`, a module's
//! master process), and the batch's fallback state directory.
//!
//! ```text
//! /var/lib/imagenext                 0755 root      (the packages create it)
//! /var/lib/imagenext/<site>          2770 <user>:<group>
//! /var/lib/imagenext/<site>/state    2770 <user>:<group>   (recursively handed over)
//! /var/lib/imagenext/<site>/cache    dir_mode <user>:<group>   (server, modules)
//! /var/lib/imagenext/<site>/originals dir_mode <user>:<group>  (server in proxy mode)
//! ```

use std::path::{Path, PathBuf};

use crate::config::{Config, Form};
use crate::error::{Error, Result};
use crate::perms::{self, create_dir_all, Accounts, Perms, SystemAccounts, User};
use crate::platform::Platform;

/// What [`prepare_site`] did (or, with `dry_run`, would do).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prepared {
    pub created: Vec<PathBuf>,
    /// Directories (and, inside `state_dir`, files) handed to the user.
    pub handed_over: Vec<PathBuf>,
}

/// The directories image/next itself owns for this site: the state
/// directory, and those under the site directory (server / module cache,
/// proxy originals). `cache_dir` in a document root (watch, batch, PHP) is
/// not listed: the site owns it.
pub fn site_dirs(config: &Config, platform: &Platform) -> Vec<PathBuf> {
    let site = platform.site_dir(&config.site);
    let mut v = vec![config.state_dir.clone()];
    for d in [&config.cache_dir, &config.root] {
        if d.starts_with(&site) {
            v.push(d.clone());
        }
    }
    v
}

/// Creates the site's directories and hands them to `user` (with `group` from
/// the settings, or the user's primary group). Run as root; without root it
/// creates what it can and hands nothing over (`user` must then be the
/// running user). `dry_run` only plans.
pub fn prepare_site(config: &Config, platform: &Platform, user: Option<&str>, dry_run: bool) -> Result<Prepared> {
    prepare_site_with(config, platform, user, dry_run, &SystemAccounts)
}

/// [`prepare_site`] looking `user` and `group` up in `accounts`.
pub fn prepare_site_with(
    config: &Config,
    platform: &Platform,
    user: Option<&str>,
    dry_run: bool,
    accounts: &dyn Accounts,
) -> Result<Prepared> {
    let mut out = Prepared::default();
    let owner: Option<User> = match user {
        Some(u) => Some(accounts.user(u)?),
        None => None,
    };
    let gid = match &config.group {
        Some(g) if !cfg!(windows) => Some(accounts.group(g)?),
        _ => owner.as_ref().map(|u| u.gid),
    };
    let state_perms = Perms {
        file_mode: 0o660,
        dir_mode: 0o2770,
        gid,
    };
    let cache_perms = Perms {
        file_mode: config.file_mode.0,
        dir_mode: config.dir_mode.0 | if config.group.is_some() { 0o2000 } else { 0 },
        gid,
    };
    let root_perms = Perms {
        file_mode: 0o644,
        dir_mode: 0o755,
        gid: None,
    };
    let site = platform.site_dir(&config.site);
    let under_site = |d: &Path| d.starts_with(&site);

    let mut plan: Vec<(PathBuf, Perms, bool)> = Vec::new(); // (dir, perms, recursive hand-over)
    if site_dirs(config, platform).iter().any(|d| under_site(d)) {
        if !platform.site_base.exists() {
            plan.push((platform.site_base.clone(), root_perms, false));
        }
        plan.push((site.clone(), state_perms, false));
    }
    plan.push((config.state_dir.clone(), state_perms, true));
    for d in [&config.cache_dir, &config.root] {
        if under_site(d) {
            plan.push((d.clone(), cache_perms, false));
        }
    }

    for (dir, p, recursive) in plan {
        let is_base = dir == platform.site_base;
        if !dir.exists() {
            out.created.push(dir.clone());
            if !dry_run {
                create_dir_all(&dir, &p)?;
            }
        }
        if is_base {
            continue; // root keeps the base
        }
        if let Some(u) = &owner {
            out.handed_over.push(dir.clone());
            if !dry_run {
                hand_over(&dir, u.uid, p.gid, p.dir_mode, recursive.then_some(p.file_mode))?;
            }
        }
    }

    // `cache_dir` in the document root (watch, batch): the root belongs to the
    // site, usually root's (`/var/www/html`), so the service user cannot
    // create `<root>/imagenext` itself. Create only `cache_dir` (its parent
    // must exist: a missing root is not ours to create) and hand it over; an
    // existing one is handed over only while it is still root's (a batch run
    // as root made it), with everything in it that root made. The copies of a
    // proxy (`root` with `origin`) placed outside the site directory are written
    // by the server the same way.
    let mut outside: Vec<&PathBuf> = vec![&config.cache_dir];
    if config.form == Form::ServerProxy {
        outside.push(&config.root);
    }
    for dir in outside {
        if under_site(dir) {
            continue;
        }
        if !dir.exists() {
            if dir.parent().is_some_and(Path::is_dir) {
                out.created.push(dir.clone());
                if !dry_run {
                    create_dir_all(dir, &cache_perms)?;
                }
                if let Some(u) = &owner {
                    out.handed_over.push(dir.clone());
                    if !dry_run {
                        set_owner_mode(dir, u.uid, cache_perms.gid, cache_perms.dir_mode)?;
                    }
                }
            }
        } else if let Some(u) = &owner {
            if u.uid != 0 && owned_by_root(dir) {
                out.handed_over.push(dir.clone());
                if !dry_run {
                    adopt_root_owned(dir, u.uid, cache_perms.gid)?;
                }
            }
        }
    }
    Ok(out)
}

/// After a run as root (`imagenext-batch run` / `convert`): hands what root
/// created in `cache_dir` and `state_dir` (variants, marks, directories,
/// records, locks) to `user`, so that the user's next run can replace them.
/// Files of other users are left alone. Returns the trees it walked.
pub fn adopt_after_root_run(config: &Config, user: &str) -> Result<Vec<PathBuf>> {
    adopt_after_root_run_with(config, user, &SystemAccounts)
}

/// [`adopt_after_root_run`] with injected `accounts`.
pub fn adopt_after_root_run_with(config: &Config, user: &str, accounts: &dyn Accounts) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    if !accounts.is_root() {
        return Ok(out);
    }
    let u = accounts.user(user)?;
    if u.uid == 0 {
        return Ok(out);
    }
    let gid = match &config.group {
        Some(g) if !cfg!(windows) => Some(accounts.group(g)?),
        _ => Some(u.gid),
    };
    for d in [&config.cache_dir, &config.state_dir] {
        if d.is_dir() {
            adopt_root_owned(d, u.uid, gid)?;
            out.push(d.clone());
        }
    }
    Ok(out)
}

fn owned_by_root(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::symlink_metadata(p).is_ok_and(|m| m.uid() == 0)
    }
    #[cfg(not(unix))]
    {
        let _ = p;
        false
    }
}

/// `chown` to `uid` (and `gid`) every entry under `dir` (and `dir`) that root
/// owns. Symbolic links are not followed, hard-linked files are left alone, and
/// the walk holds a descriptor per directory ([`crate::safefs`]): another user
/// swapping a directory for a link meanwhile changes nothing. A `dir` reached
/// through another user's link to a directory of root's is not adopted. Modes
/// are kept.
fn adopt_root_owned(dir: &Path, uid: u32, gid: Option<u32>) -> Result<()> {
    #[cfg(unix)]
    {
        let f = match crate::safefs::open_dir_for_root(dir) {
            Ok(f) => f,
            // Gone, not a directory, or a link of another user's: nothing of ours to adopt.
            Err(_) => return Ok(()),
        };
        adopt_fd(&f, dir, uid, gid)?;
    }
    #[cfg(not(unix))]
    let _ = (dir, uid, gid);
    Ok(())
}

#[cfg(unix)]
fn adopt_fd(f: &std::fs::File, path: &Path, uid: u32, gid: Option<u32>) -> Result<()> {
    use crate::safefs::{self, Kind};
    use std::os::unix::fs::MetadataExt;
    let md = f.metadata().map_err(|e| Error::io(path, e))?;
    let kind = safefs::kind(&md);
    if kind == Kind::Other {
        return Ok(());
    }
    if md.uid() == 0 {
        safefs::fchown(f, Some(uid), gid).map_err(|e| Error::io(path, e))?;
    }
    if kind == Kind::Dir {
        for name in safefs::entries(f).map_err(|e| Error::io(path, e))? {
            let p = path.join(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(
                name.as_bytes(),
            ));
            // Not a directory: opened as a file; a link or anything that cannot be opened is skipped.
            let child = safefs::open_at(f, &name, true).or_else(|_| safefs::open_at(f, &name, false));
            if let Ok(c) = child {
                adopt_fd(&c, &p, uid, gid)?;
            }
        }
    }
    Ok(())
}

/// Hands `dir` (and with `files`, everything in it) to `uid`, through
/// descriptors: symbolic links are never followed (neither `dir` itself, unless
/// root placed it, nor any inside), hard-linked files are left alone.
fn hand_over(dir: &Path, uid: u32, gid: Option<u32>, dir_mode: u32, files: Option<u32>) -> Result<()> {
    #[cfg(unix)]
    {
        let f = crate::safefs::open_dir_for_root(dir).map_err(|e| Error::io(dir, e))?;
        hand_over_fd(&f, dir, uid, gid, dir_mode, files)?;
    }
    #[cfg(not(unix))]
    let _ = (dir, uid, gid, dir_mode, files);
    Ok(())
}

#[cfg(unix)]
fn hand_over_fd(
    f: &std::fs::File,
    path: &Path,
    uid: u32,
    gid: Option<u32>,
    dir_mode: u32,
    files: Option<u32>,
) -> Result<()> {
    use crate::safefs::{self, Kind};
    set_owner_mode_fd(f, path, uid, gid, dir_mode)?;
    let Some(file_mode) = files else {
        return Ok(());
    };
    let Ok(names) = safefs::entries(f) else {
        return Ok(());
    };
    for name in names {
        let p = path.join(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(
            name.as_bytes(),
        ));
        if let Ok(d) = safefs::open_at(f, &name, true) {
            hand_over_fd(&d, &p, uid, gid, dir_mode, files)?;
        } else if let Ok(c) = safefs::open_at(f, &name, false) {
            if c.metadata().map(|m| safefs::kind(&m)).ok() == Some(Kind::File) {
                set_owner_mode_fd(&c, &p, uid, gid, file_mode)?;
            }
        }
    }
    Ok(())
}

/// [`hand_over`] of `dir` alone.
fn set_owner_mode(dir: &Path, uid: u32, gid: Option<u32>, mode: u32) -> Result<()> {
    hand_over(dir, uid, gid, mode, None)
}

/// Touches only what differs, and sets the mode before handing the entry over
/// (while root still owns it): changing the mode of another user's file needs
/// `CAP_FOWNER`, which SELinux denies to `httpd_t`. The setgid bit is
/// best-effort ([`crate::safefs::fchmod`]).
#[cfg(unix)]
fn set_owner_mode_fd(f: &std::fs::File, p: &Path, uid: u32, gid: Option<u32>, mode: u32) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let md = f.metadata().map_err(|e| Error::io(p, e))?;
    let owner_ok = md.uid() == uid && gid.is_none_or(|g| md.gid() == g);
    if !perms::mode_ok(md.mode(), mode) {
        crate::safefs::fchmod(f, mode).map_err(|e| Error::io(p, e))?;
    }
    if !owner_ok {
        crate::safefs::fchown(f, Some(uid), gid).map_err(|e| Error::io(p, e))?;
    }
    Ok(())
}

/// Which state directory `imagenext-batch` uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateChoice {
    /// The configured or default one (it exists or could be created).
    System(PathBuf),
    /// `~/.local/state/imagenext/<site>/state`: the default could not be created
    /// by this user. `check` shows it.
    User { path: PathBuf, system: PathBuf },
    /// Neither the default nor the user's fallback can be created by this
    /// user (the web server's user before the first run as root: no home, or
    /// one it cannot write). Only [`plan_batch_state`] returns it; `run` fails
    /// with [`no_state_message`].
    Unavailable { system: PathBuf, fallback: Option<PathBuf> },
}

/// Whether the running user could create `dir`: it exists, or its nearest
/// existing ancestor is writable. Creates nothing.
pub fn can_create(dir: &Path) -> bool {
    let mut p = dir.to_path_buf();
    while !p.exists() {
        if !p.pop() {
            return false;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else {
            return false;
        };
        if p == dir {
            return true;
        }
        // SAFETY: a NUL-terminated path.
        unsafe { libc::access(c.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Like [`choose_batch_state`] but creates nothing (`check`, `status`,
/// `explain`): which state directory a run by this user would use.
pub fn plan_batch_state(config: &mut Config, platform: &Platform) -> StateChoice {
    let system = config.state_dir.clone();
    if !config.defaulted.state_dir || system.exists() || can_create(&system) {
        return StateChoice::System(system);
    }
    let fallback = platform.user_state_dir(&config.site);
    match fallback {
        Some(path) if can_create(&path) => {
            config.state_dir = path.clone();
            config.defaulted.state_dir = false;
            StateChoice::User { path, system }
        }
        fallback => StateChoice::Unavailable { system, fallback },
    }
}

/// What `run` says when neither state directory can be created, and what to do.
pub fn no_state_message(system: &Path, fallback: Option<&Path>, platform: &Platform) -> String {
    let as_root = match platform.os {
        crate::platform::Os::FreeBsd => "run `imagenext-batch run` once as root",
        crate::platform::Os::Windows => "run `imagenext-batch run` once as Administrator",
        _ => "run `sudo imagenext-batch run` once",
    };
    let fb = match fallback {
        Some(f) => format!(", nor the fallback {}", f.display()),
        None => String::new(),
    };
    format!(
        "this user cannot create the state directory {}{fb}: {as_root} (it creates the site's directories and \
         hands them to the web server's user), or set state_dir",
        system.display()
    )
}

/// For `imagenext-batch`: when `state_dir` was not set and the default cannot
/// be created by this user, switches `config.state_dir` to the user's
/// fallback. An existing default directory is always kept (even if this
/// user cannot write it: the error then says so), so that a batch never
/// silently splits a site's locks and records from imagenext-watch's.
pub fn choose_batch_state(config: &mut Config, platform: &Platform) -> Result<StateChoice> {
    let system = config.state_dir.clone();
    if !config.defaulted.state_dir || system.exists() {
        return Ok(StateChoice::System(system));
    }
    match create_dir_all(&system, &Perms::state(config)?) {
        Ok(()) => Ok(StateChoice::System(system)),
        Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::PermissionDenied => {
            let Some(path) = platform.user_state_dir(&config.site) else {
                return Err(Error::Config(no_state_message(&system, None, platform)));
            };
            match create_dir_all(&path, &Perms::state(config)?) {
                Ok(()) => {}
                Err(Error::Io { source, .. }) if source.kind() == std::io::ErrorKind::PermissionDenied => {
                    return Err(Error::Config(no_state_message(&system, Some(&path), platform)));
                }
                Err(e) => return Err(e),
            }
            config.state_dir = path.clone();
            config.defaulted.state_dir = false;
            Ok(StateChoice::User { path, system })
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Form;
    use crate::platform::Os;

    fn platform(base: &Path) -> Platform {
        let mut p = Platform::for_os(Os::Linux);
        p.site_base = base.join("var/lib/imagenext");
        p.home = Some(base.join("home"));
        p
    }

    #[test]
    fn prepares_the_server_site() {
        let dir = tempfile::tempdir().unwrap();
        let p = platform(dir.path());
        let root = dir.path().join("www/html");
        let c = Config::from_input(
            Form::ServerLocal,
            crate::config::Input {
                root: Some(root.clone()),
                ..Default::default()
            },
            dir.path(),
            &p,
        )
        .unwrap();
        let plan = prepare_site(&c, &p, None, true).unwrap();
        assert!(plan.created.contains(&c.state_dir) && plan.created.contains(&c.cache_dir));
        assert!(!c.state_dir.exists(), "dry run");
        prepare_site(&c, &p, None, false).unwrap();
        assert!(c.state_dir.is_dir() && c.cache_dir.is_dir());
        assert!(!root.exists(), "the document root is not ours");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(std::fs::metadata(&c.state_dir).unwrap().mode() & 0o777, 0o770);
            // As the running user: hand over to ourselves works without root.
            let me = unsafe { libc::geteuid() }.to_string();
            let done = prepare_site(&c, &p, Some(&me), false).unwrap();
            assert!(done.handed_over.contains(&c.state_dir));
        }
    }

    #[test]
    fn creates_cache_dir_in_the_document_root() {
        let dir = tempfile::tempdir().unwrap();
        let p = platform(dir.path());
        let root = dir.path().join("www/html");
        let c = Config::from_input(
            Form::Watch,
            crate::config::Input {
                root: Some(root.clone()),
                ..Default::default()
            },
            dir.path(),
            &p,
        )
        .unwrap();
        assert_eq!(c.cache_dir, root.join("imagenext"));
        // No document root: it is not ours to create, nor is the cache in it.
        let plan = prepare_site(&c, &p, None, false).unwrap();
        assert!(!plan.created.contains(&c.cache_dir) && !root.exists());
        std::fs::create_dir_all(&root).unwrap();
        let plan = prepare_site(&c, &p, None, true).unwrap();
        assert!(plan.created.contains(&c.cache_dir) && !c.cache_dir.exists(), "dry run");
        let done = prepare_site(&c, &p, None, false).unwrap();
        assert!(done.created.contains(&c.cache_dir) && c.cache_dir.is_dir() && c.state_dir.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(std::fs::metadata(&c.cache_dir).unwrap().mode() & 0o7777, 0o755);
            // Existing and ours: nothing is handed over again.
            let me = unsafe { libc::geteuid() }.to_string();
            let again = prepare_site(&c, &p, Some(&me), false).unwrap();
            assert!(again.created.is_empty());
            assert!(!again.handed_over.contains(&c.cache_dir));
        }
    }

    #[test]
    fn creates_proxy_copies_outside_the_site() {
        let dir = tempfile::tempdir().unwrap();
        let p = platform(dir.path());
        let copies = dir.path().join("srv/copies");
        std::fs::create_dir_all(copies.parent().unwrap()).unwrap();
        let text = format!("origin = \"http://origin.example\"\nroot = \"{}\"\n", copies.display());
        let c = Config::parse(Form::ServerProxy, &text, dir.path(), &p).unwrap();
        assert_eq!(c.root, copies);
        let plan = prepare_site(&c, &p, None, true).unwrap();
        assert!(plan.created.contains(&copies) && !copies.exists(), "dry run");
        let done = prepare_site(&c, &p, None, false).unwrap();
        assert!(done.created.contains(&copies) && copies.is_dir());
        // A local root is the site's, never created.
        let root = dir.path().join("www/html");
        let text = format!("root = \"{}\"\n", root.display());
        let c = Config::parse(Form::ServerLocal, &text, dir.path(), &p).unwrap();
        prepare_site(&c, &p, None, false).unwrap();
        assert!(!root.exists());
    }

    #[test]
    fn planning_the_batch_state_creates_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let p = platform(dir.path());
        let root = dir.path().join("html");
        std::fs::create_dir_all(&root).unwrap();
        let mut c = Config::from_root_with(&root, None, None, dir.path(), &p).unwrap();
        assert!(matches!(plan_batch_state(&mut c, &p), StateChoice::System(_)));
        assert!(!dir.path().join("var").exists(), "nothing created");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if perms::is_root() {
                return;
            }
            std::fs::create_dir_all(dir.path().join("var/lib")).unwrap();
            std::fs::create_dir_all(dir.path().join("home")).unwrap();
            for d in ["var/lib", "home"] {
                std::fs::set_permissions(dir.path().join(d), std::fs::Permissions::from_mode(0o555)).unwrap();
            }
            let mut c2 = c.clone();
            let plan = plan_batch_state(&mut c2, &p);
            let mut c3 = c.clone();
            let run = choose_batch_state(&mut c3, &p);
            for d in ["var/lib", "home"] {
                std::fs::set_permissions(dir.path().join(d), std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            assert!(
                matches!(plan, StateChoice::Unavailable { fallback: Some(_), .. }),
                "{plan:?}"
            );
            match run {
                Err(Error::Config(m)) => assert!(m.contains("sudo imagenext-batch run"), "{m}"),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn batch_falls_back_to_the_users_state() {
        let dir = tempfile::tempdir().unwrap();
        let p = platform(dir.path());
        let root = dir.path().join("html");
        std::fs::create_dir_all(&root).unwrap();
        #[allow(unused_mut)]
        let mut c = Config::from_root_with(&root, None, None, dir.path(), &p).unwrap();
        // The base can be created: the system state is used.
        assert!(matches!(
            choose_batch_state(&mut c.clone(), &p).unwrap(),
            StateChoice::System(_)
        ));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if perms::is_root() {
                return; // root can always create it
            }
            std::fs::remove_dir_all(dir.path().join("var/lib/imagenext")).ok();
            std::fs::create_dir_all(dir.path().join("var/lib")).unwrap();
            std::fs::set_permissions(dir.path().join("var/lib"), std::fs::Permissions::from_mode(0o555)).unwrap();
            let choice = choose_batch_state(&mut c, &p).unwrap();
            std::fs::set_permissions(dir.path().join("var/lib"), std::fs::Permissions::from_mode(0o755)).unwrap();
            match choice {
                StateChoice::User { path, .. } => {
                    assert!(path.ends_with(format!(".local/state/imagenext/{}/state", c.site)));
                    assert_eq!(c.state_dir, path);
                    assert!(path.is_dir());
                }
                other => panic!("{other:?}"),
            }
        }
    }

    /// Accounts that know `www-data` (33:33), `me` (the running user, so a
    /// real hand-over works without root), `root` and the group `web` (1234).
    struct FakeAccounts {
        root: bool,
        me: (u32, u32),
    }

    impl FakeAccounts {
        fn new(root: bool) -> FakeAccounts {
            #[cfg(unix)]
            let me = unsafe { (libc::geteuid(), libc::getegid()) };
            #[cfg(not(unix))]
            let me = (0, 0);
            FakeAccounts { root, me }
        }
    }

    impl Accounts for FakeAccounts {
        fn user(&self, name: &str) -> Result<User> {
            let (uid, gid) = match name {
                "www-data" => (33, 33),
                "root" => (0, 0),
                "me" => self.me,
                _ => return Err(Error::Config(format!("user {name:?} does not exist"))),
            };
            Ok(User {
                name: name.into(),
                uid,
                gid,
            })
        }
        fn group(&self, name: &str) -> Result<u32> {
            match name {
                "web" => Ok(1234),
                _ => Err(Error::Config(format!("group {name:?} does not exist"))),
            }
        }
        fn is_root(&self) -> bool {
            self.root
        }
    }

    fn server_config(base: &Path, p: &Platform, extra: &str) -> Config {
        let text = format!("root = \"{}\"\n{extra}", base.join("www/html").display());
        Config::parse(Form::ServerLocal, &text, base, p).unwrap()
    }

    #[test]
    fn plans_the_hand_over_to_the_web_servers_user() {
        let dir = tempfile::tempdir().unwrap();
        let p = platform(dir.path());
        let c = server_config(dir.path(), &p, "");
        let site = p.site_dir(&c.site);
        let plan = prepare_site_with(&c, &p, Some("www-data"), true, &FakeAccounts::new(true)).unwrap();
        assert_eq!(
            plan.created,
            vec![
                p.site_base.clone(),
                site.clone(),
                c.state_dir.clone(),
                c.cache_dir.clone()
            ]
        );
        // The base stays root's; everything under the site goes to the user.
        assert_eq!(plan.handed_over, vec![site, c.state_dir.clone(), c.cache_dir.clone()]);
        assert!(!p.site_base.exists(), "dry run");
        // Without a user nothing is handed over.
        let plan = prepare_site_with(&c, &p, None, true, &FakeAccounts::new(true)).unwrap();
        assert!(plan.handed_over.is_empty() && plan.created.len() == 4);
    }

    #[test]
    fn unknown_users_and_groups_change_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let p = platform(dir.path());
        let c = server_config(dir.path(), &p, "");
        let a = FakeAccounts::new(true);
        match prepare_site_with(&c, &p, Some("nobody-here"), false, &a) {
            Err(Error::Config(m)) => assert!(m.contains("nobody-here"), "{m}"),
            other => panic!("{other:?}"),
        }
        assert!(!p.site_base.exists());
        if cfg!(unix) {
            let c = server_config(dir.path(), &p, "group = \"nogroup-here\"\n");
            assert!(prepare_site_with(&c, &p, Some("www-data"), false, &a).is_err());
            assert!(!p.site_base.exists());
            assert!(Perms::cache_with(&c, &a).is_err());
            assert!(Perms::state_with(&c, &a).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn group_and_setgid_follow_the_settings() {
        let dir = tempfile::tempdir().unwrap();
        let p = platform(dir.path());
        let a = FakeAccounts::new(true);
        let plain = server_config(dir.path(), &p, "");
        assert_eq!(
            Perms::cache_with(&plain, &a).unwrap(),
            Perms {
                file_mode: 0o644,
                dir_mode: 0o755,
                gid: None
            }
        );
        let grouped = server_config(
            dir.path(),
            &p,
            "group = \"web\"\nfile_mode = \"0664\"\ndir_mode = \"0775\"\n",
        );
        assert_eq!(
            Perms::cache_with(&grouped, &a).unwrap(),
            Perms {
                file_mode: 0o664,
                dir_mode: 0o2775,
                gid: Some(1234)
            },
            "a group makes the cache directories setgid"
        );
        assert_eq!(
            Perms::state_with(&grouped, &a).unwrap(),
            Perms {
                file_mode: 0o660,
                dir_mode: 0o2770,
                gid: Some(1234)
            }
        );
        // A numeric group needs no lookup.
        let numeric = server_config(dir.path(), &p, "group = \"4321\"\n");
        assert_eq!(Perms::state(&numeric).unwrap().gid, Some(4321));
    }

    #[cfg(unix)]
    #[test]
    fn hands_the_state_over_recursively_with_its_modes() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let p = platform(dir.path());
        let c = server_config(dir.path(), &p, "");
        let a = FakeAccounts::new(false);
        prepare_site_with(&c, &p, None, false, &a).unwrap();
        // Files a run left with other modes.
        let records = c.state_dir.join("records");
        std::fs::create_dir_all(&records).unwrap();
        std::fs::set_permissions(&records, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(records.join("data.mdb"), b"x").unwrap();
        std::fs::set_permissions(records.join("data.mdb"), std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::write(c.cache_dir.join("keep.webp"), b"x").unwrap();
        std::fs::set_permissions(c.cache_dir.join("keep.webp"), std::fs::Permissions::from_mode(0o600)).unwrap();
        let done = prepare_site_with(&c, &p, Some("me"), false, &a).unwrap();
        assert!(done.created.is_empty());
        let mode = |q: &Path| std::fs::metadata(q).unwrap().mode() & 0o7777;
        assert!(perms::mode_ok(mode(&records), 0o2770), "{:o}", mode(&records));
        assert_eq!(mode(&records.join("data.mdb")), 0o660);
        assert!(perms::mode_ok(mode(&c.state_dir), 0o2770));
        // The cache directory is handed over, not its files.
        assert_eq!(mode(&c.cache_dir.join("keep.webp")), 0o600);
        assert_eq!(std::fs::metadata(&records).unwrap().uid(), a.me.0);
    }

    /// The web server's user owns the state directory: a link or a hard link it plants there, or a link in place
    /// of the directory itself, must never make root's hand-over change the target (`/etc/shadow`). Run without
    /// root: the hand-over to `me` would chmod a followed target, which these checks see.
    #[cfg(unix)]
    #[test]
    fn the_hand_over_never_follows_links_planted_in_the_tree() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let p = platform(dir.path());
        let c = server_config(dir.path(), &p, "");
        let a = FakeAccounts::new(false);
        prepare_site_with(&c, &p, None, false, &a).unwrap();
        let mode = |q: &Path| std::fs::symlink_metadata(q).unwrap().mode() & 0o7777;
        let victim = dir.path().join("shadow");
        std::fs::write(&victim, b"secret").unwrap();
        std::fs::set_permissions(&victim, std::fs::Permissions::from_mode(0o600)).unwrap();
        let victim_dir = dir.path().join("etc");
        std::fs::create_dir(&victim_dir).unwrap();
        std::fs::set_permissions(&victim_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::os::unix::fs::symlink(&victim, c.state_dir.join("x")).unwrap();
        std::os::unix::fs::symlink(&victim_dir, c.state_dir.join("d")).unwrap();
        std::fs::hard_link(&victim, c.state_dir.join("h")).unwrap();
        prepare_site_with(&c, &p, Some("me"), false, &a).unwrap();
        assert_eq!(
            mode(&victim),
            0o600,
            "a symbolic or hard link to a file is not followed"
        );
        assert_eq!(mode(&victim_dir), 0o700, "a link to a directory is not followed");

        // The state directory itself replaced by a link: refused, the target untouched.
        let state = c.state_dir.clone();
        std::fs::rename(&state, dir.path().join("state.old")).unwrap();
        std::os::unix::fs::symlink(&victim_dir, &state).unwrap();
        assert!(prepare_site_with(&c, &p, Some("me"), false, &a).is_err());
        assert_eq!(mode(&victim_dir), 0o700);

        // perms::fix (converters fixing modes after a change of group / file_mode) does not follow either.
        let link = dir.path().join("a.jpg.webp");
        std::os::unix::fs::symlink(&victim, &link).unwrap();
        assert!(!perms::fix(&link, &Perms::inherit(), false).unwrap());
        assert_eq!(mode(&victim), 0o600);
    }

    #[test]
    fn adopts_only_after_a_run_as_root_for_another_user() {
        let dir = tempfile::tempdir().unwrap();
        let p = platform(dir.path());
        let c = server_config(dir.path(), &p, "");
        prepare_site_with(&c, &p, None, false, &FakeAccounts::new(false)).unwrap();
        // Not root: nothing to adopt.
        assert!(adopt_after_root_run_with(&c, "www-data", &FakeAccounts::new(false))
            .unwrap()
            .is_empty());
        // Root running for root: nothing either.
        assert!(adopt_after_root_run_with(&c, "root", &FakeAccounts::new(true))
            .unwrap()
            .is_empty());
        assert!(adopt_after_root_run_with(&c, "nobody-here", &FakeAccounts::new(true)).is_err());
        // Root for a user: both trees are walked (nothing here is root's, so nothing changes).
        if cfg!(unix) && !perms::is_root() {
            let walked = adopt_after_root_run_with(&c, "me", &FakeAccounts::new(true)).unwrap();
            assert_eq!(walked, vec![c.cache_dir.clone(), c.state_dir.clone()]);
        }
    }

    #[test]
    fn site_dirs_lists_only_what_image_next_owns() {
        let dir = tempfile::tempdir().unwrap();
        let p = platform(dir.path());
        let server = server_config(dir.path(), &p, "");
        assert_eq!(
            site_dirs(&server, &p),
            vec![server.state_dir.clone(), server.cache_dir.clone()]
        );
        let watch = Config::parse(
            Form::Watch,
            &format!("root = \"{}\"\n", dir.path().join("www/html").display()),
            dir.path(),
            &p,
        )
        .unwrap();
        assert_eq!(site_dirs(&watch, &p), vec![watch.state_dir.clone()]);
    }

    #[test]
    fn the_no_state_message_says_what_to_run() {
        let base = Path::new("/s");
        let linux = Platform::for_os(Os::Linux);
        let m = no_state_message(base, Some(Path::new("/home/x/.local/state")), &linux);
        assert!(m.contains("sudo imagenext-batch run") && m.contains("nor the fallback /home/x/.local/state"));
        assert!(no_state_message(base, None, &Platform::for_os(Os::FreeBsd)).contains("once as root"));
        assert!(no_state_message(base, None, &Platform::for_os(Os::Windows)).contains("Administrator"));
    }
}
