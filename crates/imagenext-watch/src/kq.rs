//! kqueue, directories only (FreeBSD; on macOS with
//! `IMAGENEXT_WATCH_BACKEND=kqueue` for testing).
//!
//! kqueue needs one open descriptor per watched vnode, so only directories
//! are watched. A change in a directory (a file created, deleted or renamed
//! into place) is found by comparing the directory's listing with the
//! previous one (names, sizes, times). A file rewritten in place does not
//! change its directory and is found by the next inventory.

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use crate::notifier::{directories, Msg, Skip};

type Listing = HashMap<OsString, (i64, i64, u64, bool)>;

struct Dir {
    path: PathBuf,
    listing: Listing,
}

struct State {
    kq: libc::c_int,
    dirs: HashMap<libc::c_int, Dir>,
    by_path: HashMap<PathBuf, libc::c_int>,
    skip: Skip,
    tx: Sender<Msg>,
}

pub struct Kqueue {
    state: Arc<Mutex<State>>,
}

fn listing(p: &Path) -> Listing {
    let mut m = HashMap::new();
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            if let Ok(md) = e.metadata() {
                m.insert(e.file_name(), (md.mtime(), md.mtime_nsec(), md.size(), md.is_dir()));
            }
        }
    }
    m
}

#[cfg(target_os = "macos")]
const OPEN_FLAGS: libc::c_int = libc::O_EVTONLY | libc::O_CLOEXEC;
#[cfg(not(target_os = "macos"))]
const OPEN_FLAGS: libc::c_int = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;

const NOTES: u32 = libc::NOTE_WRITE | libc::NOTE_DELETE | libc::NOTE_RENAME | libc::NOTE_LINK | libc::NOTE_REVOKE;

impl State {
    fn add(&mut self, dir: &Path) {
        if self.by_path.contains_key(dir) || self.skip.skips(dir) && !self.dirs.is_empty() {
            return;
        }
        let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
            return;
        };
        let fd = unsafe { libc::open(c.as_ptr(), OPEN_FLAGS) };
        if fd < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() != std::io::ErrorKind::NotFound {
                let _ = self.tx.send(Msg::Limit {
                    dir: dir.to_path_buf(),
                    error: err.to_string(),
                });
            }
            return;
        }
        let mut ev: libc::kevent = unsafe { std::mem::zeroed() };
        ev.ident = fd as _;
        ev.filter = libc::EVFILT_VNODE;
        ev.flags = libc::EV_ADD | libc::EV_CLEAR | libc::EV_ENABLE;
        ev.fflags = NOTES;
        let rc = unsafe { libc::kevent(self.kq, &ev, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
        if rc < 0 {
            let err = std::io::Error::last_os_error();
            unsafe { libc::close(fd) };
            let _ = self.tx.send(Msg::Limit {
                dir: dir.to_path_buf(),
                error: err.to_string(),
            });
            return;
        }
        self.by_path.insert(dir.to_path_buf(), fd);
        self.dirs.insert(
            fd,
            Dir {
                path: dir.to_path_buf(),
                listing: listing(dir),
            },
        );
    }

    fn remove(&mut self, fd: libc::c_int) {
        if let Some(d) = self.dirs.remove(&fd) {
            self.by_path.remove(&d.path);
            unsafe { libc::close(fd) };
        }
    }

    fn changed(&mut self, fd: libc::c_int, fflags: u32) {
        let Some(d) = self.dirs.get_mut(&fd) else { return };
        let path = d.path.clone();
        if fflags & (libc::NOTE_DELETE | libc::NOTE_RENAME | libc::NOTE_REVOKE) != 0 {
            self.remove(fd);
            let _ = self.tx.send(Msg::Changed(path));
            return;
        }
        let now = listing(&path);
        let mut changed = Vec::new();
        let mut new_dirs = Vec::new();
        for (name, v) in &now {
            if d.listing.get(name) != Some(v) {
                let p = path.join(name);
                if v.3 && !d.listing.get(name).is_some_and(|o| o.3) {
                    new_dirs.push(p.clone());
                }
                changed.push(p);
            }
        }
        for name in d.listing.keys() {
            if !now.contains_key(name) {
                changed.push(path.join(name));
            }
        }
        d.listing = now;
        for nd in new_dirs {
            if !self.skip.skips(&nd) {
                for sub in directories(&nd, &self.skip) {
                    self.add(&sub);
                }
            }
        }
        for p in changed {
            if !self.skip.skips(&p) {
                let _ = self.tx.send(Msg::Changed(p));
            }
        }
    }
}

impl Kqueue {
    pub fn start(skip: Skip, tx: Sender<Msg>) -> std::io::Result<Kqueue> {
        let kq = unsafe { libc::kqueue() };
        if kq < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let state = Arc::new(Mutex::new(State {
            kq,
            dirs: HashMap::new(),
            by_path: HashMap::new(),
            skip,
            tx,
        }));
        let s2 = state.clone();
        std::thread::Builder::new().name("kqueue".into()).spawn(move || {
            let mut events: Vec<libc::kevent> = vec![unsafe { std::mem::zeroed() }; 64];
            let timeout = libc::timespec { tv_sec: 1, tv_nsec: 0 };
            loop {
                let n = unsafe {
                    libc::kevent(
                        kq,
                        std::ptr::null(),
                        0,
                        events.as_mut_ptr(),
                        events.len() as _,
                        &timeout,
                    )
                };
                if n < 0 {
                    if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    let st = s2.lock().unwrap();
                    let _ = st
                        .tx
                        .send(Msg::Rescan(format!("kqueue: {}", std::io::Error::last_os_error())));
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    continue;
                }
                let mut st = s2.lock().unwrap();
                for ev in &events[..n as usize] {
                    st.changed(ev.ident as libc::c_int, ev.fflags);
                }
            }
        })?;
        Ok(Kqueue { state })
    }

    /// Watches `dir` and every directory below it.
    pub fn add_tree(&self, dir: &Path) {
        let mut st = self.state.lock().unwrap();
        let skip = st.skip.clone();
        for d in directories(dir, &skip) {
            st.add(&d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Receiver};
    use std::time::{Duration, Instant};

    fn wait_changed(rx: &Receiver<Msg>, want: &Path) {
        let until = Instant::now() + Duration::from_secs(10);
        let mut seen = Vec::new();
        while Instant::now() < until {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Msg::Changed(p)) if p == want => return,
                Ok(m) => seen.push(format!("{m:?}")),
                Err(_) => {}
            }
        }
        panic!("no change for {}; got {seen:?}", want.display());
    }

    #[test]
    fn directory_listings_report_created_removed_and_new_directories() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("imagenext")).unwrap();
        let (tx, rx) = channel();
        let k = Kqueue::start(Skip(vec![root.join("imagenext")]), tx).unwrap();
        k.add_tree(&root);
        // A file created, then removed.
        std::fs::write(root.join("a.jpg"), "x").unwrap();
        wait_changed(&rx, &root.join("a.jpg"));
        std::fs::remove_file(root.join("a.jpg")).unwrap();
        wait_changed(&rx, &root.join("a.jpg"));
        // A new directory is watched too.
        std::fs::create_dir(root.join("sub")).unwrap();
        wait_changed(&rx, &root.join("sub"));
        std::fs::write(root.join("sub/b.png"), "x").unwrap();
        wait_changed(&rx, &root.join("sub/b.png"));
        // The skipped cache and hidden files are not reported.
        std::fs::write(root.join("imagenext/a.jpg.webp"), "x").unwrap();
        std::fs::write(root.join(".tmp"), "x").unwrap();
        std::fs::write(root.join("c.jpg"), "x").unwrap();
        wait_changed(&rx, &root.join("c.jpg"));
        std::thread::sleep(Duration::from_millis(300));
        for m in rx.try_iter() {
            if let Msg::Changed(p) = m {
                assert!(
                    !p.starts_with(root.join("imagenext")) && !p.ends_with(".tmp"),
                    "{}",
                    p.display()
                );
            }
        }
        // A watched directory removed: reported as changed.
        std::fs::remove_dir_all(root.join("sub")).unwrap();
        wait_changed(&rx, &root.join("sub"));
    }
}
