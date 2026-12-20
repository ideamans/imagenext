//! Change notifications.
//!
//! | System | Backend | |
//! |---|---|---|
//! | Linux | inotify (notify crate), one watch per directory | `watch.limit` when the system limit is reached |
//! | FreeBSD | kqueue, directories only ([`crate::kq`]) | a file rewritten in place is found by the inventories |
//! | macOS | FSEvents (notify crate), one stream for the tree | `IMAGENEXT_WATCH_BACKEND=kqueue` tries the FreeBSD backend |
//! | Windows | ReadDirectoryChangesW (notify crate), the whole tree | |
//!
//! Every backend sends [`Msg`]s: a path that changed (file or directory,
//! created, modified, removed or renamed), or a request for an inventory
//! when notifications were lost.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

#[derive(Debug)]
pub enum Msg {
    /// Something changed at this path (it may no longer exist).
    Changed(PathBuf),
    /// Notifications were lost (queue overflow, backend error): run an inventory.
    Rescan(String),
    /// A directory could not be watched (the system limit): only the inventories cover it.
    Limit { dir: PathBuf, error: String },
}

/// Paths below which nothing is watched (cache and state inside the root).
#[derive(Debug, Clone)]
pub struct Skip(pub Vec<PathBuf>);

impl Skip {
    pub fn skips(&self, p: &Path) -> bool {
        self.0.iter().any(|s| p.starts_with(s))
            || p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.'))
    }
}

/// Every directory under `root` (itself included) that is watched.
pub fn directories(root: &Path, skip: &Skip) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        out.push(d.clone());
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                let p = e.path();
                if !skip.skips(&p) {
                    stack.push(p);
                }
            }
        }
    }
    out
}

/// A running source of [`Msg`]s ([`Notifier`] in the service).
pub trait Watching: Send {
    /// A new directory appeared: watch it too (backends that watch per directory).
    fn add_tree(&mut self, dir: &Path, tx: &Sender<Msg>);
    /// The backend, for logs.
    fn describe(&self) -> &'static str;
}

/// Starts the change notifications for a root. `Err` means none at all: the
/// watcher logs `watch.unsupported` and relies on the inventories.
pub trait EventSource {
    fn start(&self, root: &Path, skip: Skip, tx: Sender<Msg>) -> Result<Box<dyn Watching>, String>;
}

/// The operating system's notifications ([`Notifier::start`]).
pub struct SystemEvents;

impl EventSource for SystemEvents {
    fn start(&self, root: &Path, skip: Skip, tx: Sender<Msg>) -> Result<Box<dyn Watching>, String> {
        Notifier::start(root, skip, tx).map(|n| Box::new(n) as Box<dyn Watching>)
    }
}

impl Watching for Notifier {
    fn add_tree(&mut self, dir: &Path, tx: &Sender<Msg>) {
        Notifier::add_tree(self, dir, tx)
    }
    fn describe(&self) -> &'static str {
        Notifier::describe(self)
    }
}

pub enum Notifier {
    /// One watch per directory (Linux inotify).
    PerDir { w: notify::RecommendedWatcher, skip: Skip },
    /// One watch for the whole tree (FSEvents, ReadDirectoryChangesW).
    Tree { _w: notify::RecommendedWatcher },
    #[cfg(any(target_os = "freebsd", target_os = "macos"))]
    Kqueue(crate::kq::Kqueue),
}

fn handler(tx: Sender<Msg>) -> impl FnMut(notify::Result<notify::Event>) + Send + 'static {
    use notify::event::{AccessKind, AccessMode, EventKind};
    move |res| match res {
        Ok(ev) => {
            if ev.need_rescan() {
                let _ = tx.send(Msg::Rescan("the system reported lost notifications".into()));
                return;
            }
            match ev.kind {
                EventKind::Access(AccessKind::Close(AccessMode::Write)) => {}
                EventKind::Access(_) => return,
                _ => {}
            }
            for p in ev.paths {
                let _ = tx.send(Msg::Changed(p));
            }
        }
        Err(e) => {
            let _ = tx.send(Msg::Rescan(e.to_string()));
        }
    }
}

impl Notifier {
    /// Starts watching `root`. `Err` means no notifications at all: the
    /// caller logs `watch.unsupported` and relies on the inventories.
    pub fn start(root: &Path, skip: Skip, tx: Sender<Msg>) -> Result<Notifier, String> {
        #[cfg(any(target_os = "freebsd", target_os = "macos"))]
        {
            let want_kq =
                cfg!(target_os = "freebsd") || std::env::var("IMAGENEXT_WATCH_BACKEND").is_ok_and(|v| v == "kqueue");
            if want_kq {
                let k = crate::kq::Kqueue::start(skip, tx).map_err(|e| e.to_string())?;
                k.add_tree(root);
                return Ok(Notifier::Kqueue(k));
            }
        }
        if cfg!(target_os = "linux") {
            let w = notify::recommended_watcher(handler(tx.clone())).map_err(|e| e.to_string())?;
            let mut n = Notifier::PerDir { w, skip };
            n.add_tree_with(root, &tx);
            Ok(n)
        } else {
            use notify::Watcher;
            let mut w = notify::recommended_watcher(handler(tx)).map_err(|e| e.to_string())?;
            w.watch(root, notify::RecursiveMode::Recursive)
                .map_err(|e| e.to_string())?;
            Ok(Notifier::Tree { _w: w })
        }
    }

    fn add_tree_with(&mut self, dir: &Path, tx: &Sender<Msg>) {
        if let Notifier::PerDir { w, skip } = self {
            use notify::Watcher;
            for d in directories(dir, skip) {
                if let Err(e) = w.watch(&d, notify::RecursiveMode::NonRecursive) {
                    if matches!(e.kind, notify::ErrorKind::PathNotFound) {
                        continue;
                    }
                    let _ = tx.send(Msg::Limit {
                        dir: d.clone(),
                        error: e.to_string(),
                    });
                }
            }
        }
    }

    /// A new directory appeared: watch it and its subdirectories (backends
    /// that watch per directory).
    pub fn add_tree(&mut self, dir: &Path, tx: &Sender<Msg>) {
        match self {
            Notifier::PerDir { .. } => self.add_tree_with(dir, tx),
            Notifier::Tree { .. } => {}
            #[cfg(any(target_os = "freebsd", target_os = "macos"))]
            Notifier::Kqueue(k) => k.add_tree(dir),
        }
    }

    pub fn describe(&self) -> &'static str {
        match self {
            Notifier::PerDir { .. } => "inotify, one watch per directory",
            Notifier::Tree { .. } => {
                if cfg!(windows) {
                    "ReadDirectoryChangesW"
                } else {
                    "FSEvents"
                }
            }
            #[cfg(any(target_os = "freebsd", target_os = "macos"))]
            Notifier::Kqueue(_) => "kqueue, directories only",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, AccessMode, CreateKind, EventKind, Flag, ModifyKind, RemoveKind, RenameMode};
    use std::sync::mpsc::{channel, Receiver};

    fn drain(rx: &Receiver<Msg>) -> Vec<String> {
        rx.try_iter()
            .map(|m| match m {
                Msg::Changed(p) => format!("changed {}", p.display()),
                Msg::Rescan(w) => format!("rescan {w}"),
                Msg::Limit { dir, error } => format!("limit {} {error}", dir.display()),
            })
            .collect()
    }

    #[test]
    fn notify_events_become_messages() {
        let (tx, rx) = channel();
        let mut h = handler(tx);
        let ev = |k: EventKind, p: &str| Ok(notify::Event::new(k).add_path(PathBuf::from(p)));
        h(ev(EventKind::Create(CreateKind::File), "/r/a.jpg"));
        h(ev(EventKind::Modify(ModifyKind::Name(RenameMode::Both)), "/r/b.jpg"));
        h(ev(EventKind::Remove(RemoveKind::File), "/r/c.jpg"));
        // Closing after a write counts; reading does not.
        h(ev(EventKind::Access(AccessKind::Close(AccessMode::Write)), "/r/d.jpg"));
        h(ev(EventKind::Access(AccessKind::Close(AccessMode::Read)), "/r/e.jpg"));
        h(ev(EventKind::Access(AccessKind::Open(AccessMode::Any)), "/r/f.jpg"));
        // A rename with both paths: both changed.
        h(Ok(notify::Event::new(EventKind::Modify(ModifyKind::Name(
            RenameMode::Both,
        )))
        .add_path(PathBuf::from("/r/old.jpg"))
        .add_path(PathBuf::from("/r/new.jpg"))));
        assert_eq!(
            drain(&rx),
            vec![
                "changed /r/a.jpg",
                "changed /r/b.jpg",
                "changed /r/c.jpg",
                "changed /r/d.jpg",
                "changed /r/old.jpg",
                "changed /r/new.jpg"
            ]
        );
        // Lost events and backend errors ask for an inventory.
        h(Ok(notify::Event::new(EventKind::Other)
            .set_flag(Flag::Rescan)
            .add_path(PathBuf::from("/r/x"))));
        h(Err(notify::Error::generic("queue overflow")));
        assert_eq!(
            drain(&rx),
            vec!["rescan the system reported lost notifications", "rescan queue overflow"]
        );
    }

    #[test]
    fn skipped_paths_and_watched_directories() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for d in ["a/b", "imagenext/img", ".git/objects", "state", "c"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("a/file.jpg"), "").unwrap();
        let skip = Skip(vec![root.join("imagenext"), root.join("state")]);
        assert!(skip.skips(&root.join("imagenext/img/a.jpg.webp")));
        assert!(skip.skips(&root.join(".git")));
        assert!(skip.skips(&root.join("a/.hidden.jpg")));
        assert!(!skip.skips(&root.join("a/b")));
        let mut got: Vec<PathBuf> = directories(root, &skip)
            .into_iter()
            .map(|p| p.strip_prefix(root).unwrap().to_path_buf())
            .collect();
        got.sort();
        let want: Vec<PathBuf> = ["", "a", "a/b", "c"].iter().map(PathBuf::from).collect();
        assert_eq!(got, want);
        // A root that cannot be read is still listed (watching it reports the error).
        assert_eq!(directories(&root.join("missing"), &skip).len(), 1);
    }

    #[test]
    fn the_system_backend_starts_and_reports_changes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (tx, rx) = channel();
        let mut w = SystemEvents.start(&root, Skip(vec![]), tx.clone()).unwrap();
        assert!(!w.describe().is_empty());
        std::fs::create_dir(root.join("new")).unwrap();
        w.add_tree(&root.join("new"), &tx);
        std::fs::write(root.join("new/a.jpg"), "x").unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut seen = Vec::new();
        while std::time::Instant::now() < until {
            if let Ok(Msg::Changed(p)) = rx.recv_timeout(std::time::Duration::from_millis(100)) {
                seen.push(p.clone());
                if p.ends_with("new/a.jpg") || p.ends_with("new") {
                    return;
                }
            }
        }
        panic!("no notification for new/a.jpg; got {seen:?}");
    }
}
