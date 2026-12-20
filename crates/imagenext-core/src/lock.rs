//! Optimistic locks for a simple converter (`reference/cache-layout#locks`).
//!
//! A lock is a file created exclusively, holding the PID and host of its
//! holder (and, for a slot, the image). The holder refreshes the file's time
//! every minute ([`HEARTBEAT`], a shared background thread), so a long run
//! keeps its lock. A lock not refreshed for [`STALE_AFTER`], or whose PID no
//! longer exists on this host, is taken over; the caller logs `lock.stale`.

use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use crate::error::{Error, Result};
use crate::perms::{apply_file, Perms};

/// How often a holder refreshes its lock.
pub const HEARTBEAT: Duration = Duration::from_secs(60);
/// A lock not refreshed for this long is taken over.
pub const STALE_AFTER: Duration = Duration::from_secs(300);

/// Who holds a lock, as written in the file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Holder {
    pub pid: u32,
    pub host: String,
    /// A slot's image (`img/a.jpg`).
    pub path: Option<String>,
    /// Distinguishes two holders with the same PID (threads of one process).
    pub token: String,
}

impl Holder {
    fn render(&self) -> String {
        let mut s = format!("pid={}\nhost={}\ntoken={}\n", self.pid, self.host, self.token);
        if let Some(p) = &self.path {
            s.push_str(&format!("path={p}\n"));
        }
        s
    }

    fn parse(text: &str) -> Holder {
        let mut h = Holder::default();
        for line in text.lines() {
            match line.split_once('=') {
                Some(("pid", v)) => h.pid = v.trim().parse().unwrap_or(0),
                Some(("host", v)) => h.host = v.trim().to_string(),
                Some(("token", v)) => h.token = v.trim().to_string(),
                Some(("path", v)) => h.path = Some(v.to_string()),
                _ => {}
            }
        }
        h
    }

    /// `pid 123 on web1`
    pub fn describe(&self) -> String {
        if self.pid == 0 {
            "an unknown process".into()
        } else {
            format!("pid {} on {}", self.pid, self.host)
        }
    }
}

impl std::fmt::Display for Holder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.describe())
    }
}

/// This machine's name.
pub fn hostname() -> String {
    static HOST: OnceLock<String> = OnceLock::new();
    HOST.get_or_init(|| {
        #[cfg(unix)]
        {
            let mut buf = [0u8; 256];
            // SAFETY: valid buffer.
            if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0 {
                let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                return String::from_utf8_lossy(&buf[..end]).into_owned();
            }
            "localhost".into()
        }
        #[cfg(not(unix))]
        {
            std::env::var("COMPUTERNAME").unwrap_or_else(|_| "localhost".into())
        }
    })
    .clone()
}

/// True when a process with this PID exists on this machine.
pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: signal 0 only checks for existence.
        let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
        rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: plain Win32 calls with valid arguments.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                // Access denied means it exists.
                return std::io::Error::last_os_error().raw_os_error() == Some(5);
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(h, &mut code);
            CloseHandle(h);
            ok != 0 && code == STILL_ACTIVE as u32
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        true
    }
}

/// The machine and process locks are taken from, and which processes exist on
/// it. [`ThisHost`] is the real one; tests inject another to play a holder on
/// another host, a dead holder or a reused PID without spawning processes.
pub trait Host {
    /// This machine's name ([`hostname`]).
    fn name(&self) -> String;
    /// The PID written into a lock taken here.
    fn pid(&self) -> u32;
    /// True when a process with this PID exists on this machine ([`pid_alive`]).
    fn alive(&self, pid: u32) -> bool;
}

/// The running process on this machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct ThisHost;

impl Host for ThisHost {
    fn name(&self) -> String {
        hostname()
    }
    fn pid(&self) -> u32 {
        std::process::id()
    }
    fn alive(&self, pid: u32) -> bool {
        pid_alive(pid)
    }
}

/// Why the time of the lock at `path` makes it stale: not refreshed for
/// [`STALE_AFTER`], or refreshed more than [`STALE_AFTER`] in the future (a
/// clock stepped back since it was written: without this, such a lock would
/// block until the clock caught up, for as long as the step).
fn age_reason(path: &Path, holder: &Holder, now: SystemTime) -> Option<String> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    match now.duration_since(modified) {
        Ok(age) if age >= STALE_AFTER => Some(format!("not refreshed for {}s (held by {holder})", age.as_secs())),
        Err(e) if e.duration() >= STALE_AFTER => Some(format!(
            "refreshed {}s in the future: the clock was set back (held by {holder})",
            e.duration().as_secs()
        )),
        _ => None,
    }
}

/// Why a lock is stale, or `None`.
pub fn stale_reason(path: &Path, holder: &Holder, now: SystemTime) -> Option<String> {
    stale_reason_on(path, holder, now, &ThisHost)
}

/// [`stale_reason`] as seen from `host`.
pub fn stale_reason_on(path: &Path, holder: &Holder, now: SystemTime, host: &dyn Host) -> Option<String> {
    if let Some(why) = age_reason(path, holder, now) {
        return Some(why);
    }
    if holder.host == host.name() && holder.pid != 0 && !host.alive(holder.pid) {
        return Some(format!("process {} no longer exists", holder.pid));
    }
    None
}

/// Reads who holds the lock at `path`, if anyone.
pub fn read_holder(path: &Path) -> Option<Holder> {
    std::fs::read_to_string(path).ok().map(|t| Holder::parse(&t))
}

/// A held lock: refreshed by the heartbeat thread, removed on drop.
#[derive(Debug)]
pub struct Lock {
    path: PathBuf,
    holder: Holder,
    took_over: Option<(Holder, String)>,
}

impl Lock {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The previous holder and why its lock was stale, when this lock was
    /// taken over: log `lock.stale`.
    pub fn took_over(&self) -> Option<&(Holder, String)> {
        self.took_over.as_ref()
    }

    /// Refreshes the time now (the heartbeat does it every minute).
    pub fn touch(&self) {
        touch(&self.path);
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        heartbeat().lock().unwrap().remove(&self.path);
        // Only remove our own lock (it may have been taken over meanwhile).
        if read_holder(&self.path).is_some_and(|h| h.token == self.holder.token) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// The result of [`try_lock`].
#[derive(Debug)]
pub enum TryLock {
    Acquired(Lock),
    Held(Holder),
}

fn token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}-{:x}", nanos, N.fetch_add(1, Ordering::Relaxed))
}

/// Tries to take the lock at `path` (its directory must exist). `now` decides
/// staleness (injected for tests).
pub fn try_lock(path: &Path, slot_path: Option<&str>, perms: &Perms, now: SystemTime) -> Result<TryLock> {
    try_lock_on(path, slot_path, perms, now, &ThisHost)
}

/// [`try_lock`] from `host`: its PID and name go into the lock, and it tells
/// whether the holder of an existing lock still runs.
pub fn try_lock_on(
    path: &Path,
    slot_path: Option<&str>,
    perms: &Perms,
    now: SystemTime,
    host: &dyn Host,
) -> Result<TryLock> {
    let holder = Holder {
        pid: host.pid(),
        host: host.name(),
        path: slot_path.map(String::from),
        token: token(),
    };
    let mut took_over = None;
    for _ in 0..3 {
        match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(mut f) => {
                f.write_all(holder.render().as_bytes())
                    .map_err(|e| Error::io(path, e))?;
                let _ = apply_file(&f, perms.file_mode, perms.gid);
                heartbeat().lock().unwrap().insert(path.to_path_buf());
                ensure_heartbeat_thread();
                return Ok(TryLock::Acquired(Lock {
                    path: path.to_path_buf(),
                    holder,
                    took_over,
                }));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let Some(other) = read_holder(path) else {
                    continue; // removed meanwhile
                };
                // A lock being written has no content yet: treat as held.
                if other.pid == 0 && other.token.is_empty() {
                    let readable = std::fs::metadata(path).and_then(|m| m.modified()).is_ok();
                    if readable && age_reason(path, &other, now).is_none() {
                        return Ok(TryLock::Held(other));
                    }
                }
                match stale_reason_on(path, &other, now, host) {
                    Some(why) => {
                        let _ = std::fs::remove_file(path);
                        took_over = Some((other, why));
                    }
                    None => return Ok(TryLock::Held(other)),
                }
            }
            Err(e) => return Err(Error::io(path, e)),
        }
    }
    match read_holder(path) {
        Some(h) => Ok(TryLock::Held(h)),
        None => Err(Error::Io {
            path: path.display().to_string(),
            source: std::io::Error::other("the lock kept changing hands"),
        }),
    }
}

fn touch(p: &Path) {
    if let Ok(f) = OpenOptions::new().write(true).open(p) {
        let _ = f.set_modified(SystemTime::now());
    }
}

fn heartbeat() -> &'static Mutex<HashSet<PathBuf>> {
    static HELD: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    HELD.get_or_init(Default::default)
}

fn ensure_heartbeat_thread() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("imagenext-lock-heartbeat".into())
            .spawn(|| loop {
                std::thread::sleep(HEARTBEAT);
                let paths: Vec<PathBuf> = heartbeat().lock().unwrap().iter().cloned().collect();
                for p in paths {
                    touch(&p);
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclusive_and_released() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("worker.lock");
        let now = SystemTime::now();
        let TryLock::Acquired(a) = try_lock(&p, None, &Perms::inherit(), now).unwrap() else {
            panic!()
        };
        match try_lock(&p, None, &Perms::inherit(), now).unwrap() {
            TryLock::Held(h) => {
                assert_eq!(h.pid, std::process::id());
                assert_eq!(h.host, hostname());
            }
            other => panic!("{other:?}"),
        }
        drop(a);
        assert!(!p.exists());
        assert!(matches!(
            try_lock(&p, None, &Perms::inherit(), now).unwrap(),
            TryLock::Acquired(_)
        ));
    }

    #[test]
    fn stale_after_five_minutes() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("worker.lock");
        let now = SystemTime::now();
        let TryLock::Acquired(a) = try_lock(&p, None, &Perms::inherit(), now).unwrap() else {
            panic!()
        };
        std::mem::forget(a); // a holder that stopped refreshing
        let later = now + STALE_AFTER + Duration::from_secs(1);
        match try_lock(&p, None, &Perms::inherit(), later).unwrap() {
            TryLock::Acquired(l) => assert!(l.took_over().unwrap().1.contains("not refreshed")),
            other => panic!("{other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn dead_pid_on_this_host_is_taken_over_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("worker.lock");
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        std::fs::write(&p, format!("pid={pid}\nhost={}\ntoken=x\n", hostname())).unwrap();
        match try_lock(&p, None, &Perms::inherit(), SystemTime::now()).unwrap() {
            TryLock::Acquired(l) => assert!(l.took_over().unwrap().1.contains("no longer exists")),
            other => panic!("{other:?}"),
        }
        // Another host's lock is trusted until it is 5 minutes old.
        let q = dir.path().join("other.lock");
        std::fs::write(&q, format!("pid={pid}\nhost=elsewhere\ntoken=y\n")).unwrap();
        assert!(matches!(
            try_lock(&q, None, &Perms::inherit(), SystemTime::now()).unwrap(),
            TryLock::Held(_)
        ));
    }

    #[test]
    fn a_taken_over_lock_is_not_removed_by_its_old_holder() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("worker.lock");
        let now = SystemTime::now();
        let TryLock::Acquired(old) = try_lock(&p, None, &Perms::inherit(), now).unwrap() else {
            panic!()
        };
        let TryLock::Acquired(_new) = try_lock(&p, None, &Perms::inherit(), now + STALE_AFTER * 2).unwrap() else {
            panic!()
        };
        drop(old);
        assert!(p.exists(), "the new holder keeps its lock");
    }

    /// A host whose name, PID and living processes the test decides.
    struct FakeHost {
        name: &'static str,
        pid: u32,
        alive: Vec<u32>,
    }

    impl Host for FakeHost {
        fn name(&self) -> String {
            self.name.into()
        }
        fn pid(&self) -> u32 {
            self.pid
        }
        fn alive(&self, pid: u32) -> bool {
            pid == self.pid || self.alive.contains(&pid)
        }
    }

    fn web1(alive: &[u32]) -> FakeHost {
        FakeHost {
            name: "web1",
            pid: 4242,
            alive: alive.to_vec(),
        }
    }

    fn set_mtime(p: &Path, t: SystemTime) {
        OpenOptions::new().write(true).open(p).unwrap().set_modified(t).unwrap();
    }

    fn write_lock(p: &Path, text: &str, t: SystemTime) {
        std::fs::write(p, text).unwrap();
        set_mtime(p, t);
    }

    fn take(p: &Path, now: SystemTime, host: &dyn Host) -> TryLock {
        try_lock_on(p, None, &Perms::inherit(), now, host).unwrap()
    }

    #[test]
    fn the_host_identity_goes_into_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("slot.lock");
        let now = SystemTime::now();
        let TryLock::Acquired(l) = try_lock_on(&p, Some("img/a b=c.jpg"), &Perms::inherit(), now, &web1(&[])).unwrap()
        else {
            panic!()
        };
        assert_eq!(l.path(), p);
        assert!(l.took_over().is_none());
        let h = read_holder(&p).unwrap();
        assert_eq!((h.pid, h.host.as_str()), (4242, "web1"));
        assert_eq!(h.path.as_deref(), Some("img/a b=c.jpg"), "a value may hold `=`");
        assert!(!h.token.is_empty());
        assert_eq!(h.to_string(), "pid 4242 on web1");
        // Held for everyone else while it is refreshed, even on the same host.
        match take(&p, now, &web1(&[])) {
            TryLock::Held(other) => assert_eq!(other, h),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_dead_holder_on_this_host_is_taken_over_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("worker.lock");
        let now = SystemTime::now();
        write_lock(&p, "pid=77\nhost=web1\ntoken=t\n", now);
        match take(&p, now, &web1(&[])) {
            TryLock::Acquired(l) => {
                let (old, why) = l.took_over().unwrap();
                assert_eq!(old.pid, 77);
                assert_eq!(why, "process 77 no longer exists");
                assert_eq!(read_holder(&p).unwrap().pid, 4242);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_reused_pid_keeps_the_lock_until_it_ages() {
        // PID 77 is dead and reused by another process: the lock looks alive
        // and only its age frees it.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("worker.lock");
        let now = SystemTime::now();
        write_lock(&p, "pid=77\nhost=web1\ntoken=t\n", now);
        assert!(matches!(take(&p, now, &web1(&[77])), TryLock::Held(_)));
        let later = now + STALE_AFTER;
        match take(&p, later, &web1(&[77])) {
            TryLock::Acquired(l) => assert!(l.took_over().unwrap().1.starts_with("not refreshed for 300s")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn another_hosts_pid_is_never_probed() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("worker.lock");
        let now = SystemTime::now();
        write_lock(&p, "pid=77\nhost=web2\ntoken=t\n", now);
        let just_before = now + STALE_AFTER - Duration::from_secs(1);
        assert!(matches!(take(&p, just_before, &web1(&[])), TryLock::Held(_)));
        assert!(stale_reason_on(&p, &read_holder(&p).unwrap(), just_before, &web1(&[])).is_none());
        assert!(matches!(take(&p, now + STALE_AFTER, &web1(&[])), TryLock::Acquired(_)));
    }

    #[test]
    fn clock_set_back() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("worker.lock");
        let now = SystemTime::now();
        // A little ahead (another process's clock, rounding): still held.
        write_lock(&p, "pid=77\nhost=web2\ntoken=t\n", now + Duration::from_secs(60));
        assert!(matches!(take(&p, now, &web1(&[])), TryLock::Held(_)));
        // Written before the clock was set back by an hour: without a limit it
        // would block for that hour.
        set_mtime(&p, now + Duration::from_secs(3600));
        match take(&p, now, &web1(&[])) {
            TryLock::Acquired(l) => assert!(l.took_over().unwrap().1.contains("in the future"), "{l:?}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_lock_being_written_is_held_while_fresh() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("worker.lock");
        let now = SystemTime::now();
        for content in ["", "garbage without fields\n", "pid=notanumber\n"] {
            write_lock(&p, content, now);
            match take(&p, now, &web1(&[])) {
                TryLock::Held(h) => assert_eq!(h.describe(), "an unknown process", "{content:?}"),
                other => panic!("{content:?}: {other:?}"),
            }
            // Stays empty past the limit: its writer died.
            match take(&p, now + STALE_AFTER, &web1(&[])) {
                TryLock::Acquired(l) => {
                    assert!(l.took_over().is_some());
                    drop(l);
                }
                other => panic!("{content:?}: {other:?}"),
            }
            assert!(!p.exists(), "released");
            // From an hour in the future: taken over too.
            write_lock(&p, content, now + Duration::from_secs(3600));
            assert!(matches!(take(&p, now, &web1(&[])), TryLock::Acquired(_)), "{content:?}");
        }
    }

    #[test]
    fn touch_keeps_a_long_run_fresh() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("worker.lock");
        let start = SystemTime::now() - STALE_AFTER * 2;
        let TryLock::Acquired(l) = take(&p, start, &web1(&[])) else {
            panic!()
        };
        set_mtime(&p, start);
        let holder = read_holder(&p).unwrap();
        assert!(stale_reason_on(&p, &holder, SystemTime::now(), &web1(&[])).is_some());
        l.touch();
        assert!(stale_reason_on(&p, &holder, SystemTime::now(), &web1(&[])).is_none());
    }

    #[test]
    fn a_missing_directory_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("no/such/dir/worker.lock");
        assert!(matches!(
            try_lock_on(&p, None, &Perms::inherit(), SystemTime::now(), &web1(&[])),
            Err(Error::Io { .. })
        ));
    }

    #[test]
    fn holder_text_round_trips() {
        let h = Holder {
            pid: 12,
            host: "h".into(),
            path: Some("a/b.jpg".into()),
            token: "x-1".into(),
        };
        assert_eq!(Holder::parse(&h.render()), h);
        assert_eq!(Holder::parse("pid=1\nunknown=2\nnoequals\n").pid, 1);
        assert_eq!(Holder::default().describe(), "an unknown process");
    }

    #[test]
    fn this_host_is_alive() {
        assert!(ThisHost.alive(ThisHost.pid()));
        assert!(!ThisHost.alive(0));
        assert_eq!(ThisHost.name(), hostname());
    }
}
