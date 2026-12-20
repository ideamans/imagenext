//! The watcher: an inventory right after start, then convert or remove a
//! few seconds (`settle`) after an original changes, and an inventory on
//! the `inventory` schedule, after lost notifications, after a burst (a
//! deploy) and when `cache_dir` vanished.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use imagenext_cli::lastrun;
use imagenext_core::fsinfo::{self, FsKind};
use imagenext_core::log::{events, Event};
use imagenext_core::{exit, Config, Error, Logger, RelPath};
use imagenext_worker::{lock_site, reset_locked, RunOptions, Worker};

use crate::notifier::{EventSource, Msg, Skip, SystemEvents, Watching};
use crate::schedule::Schedule;

/// More pending changes than this are handled as one inventory (`burst`).
const BURST: usize = 1000;

type ExitNow = Box<dyn Fn() + Send>;

/// Shared between the loop and whoever stops it (signal handler, Windows
/// service control).
#[derive(Clone, Default)]
pub struct Stopper {
    stop: Arc<AtomicBool>,
    /// Set while an inventory runs: a stop then ends the process at once
    /// (finished conversions are kept; the rest is converted next time).
    busy: Arc<AtomicBool>,
    exit_now: Arc<Mutex<Option<ExitNow>>>,
}

impl Stopper {
    pub fn request(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if self.busy.load(Ordering::SeqCst) {
            if let Some(f) = self.exit_now.lock().unwrap().as_ref() {
                f();
            }
        }
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
}

pub fn run(config: Config, config_path: &Path, log: Logger, stopper: Stopper, version: &str) -> i32 {
    run_with(config, config_path, log, stopper, version, &SystemEvents)
}

/// [`run`] with the change notifications from `events` (tests send their own).
pub fn run_with(
    config: Config,
    config_path: &Path,
    log: Logger,
    stopper: Stopper,
    version: &str,
    events: &dyn EventSource,
) -> i32 {
    let cfg = config;
    STARTED.store(false, Ordering::SeqCst);
    LAST_ERROR.lock().unwrap().take();
    log.emit(
        Event::info(events::START)
            .field("version", version)
            .field("config", config_path.display().to_string())
            .text(format!("imagenext-watch {version} ({})", config_path.display())),
    );
    let code = run_inner(cfg.clone(), &log, &stopper, events);
    // Only a watcher that held the lock records its stop (another one that
    // found the lock taken must not overwrite the running one's record).
    if code != exit::LOCKED && STARTED.load(Ordering::SeqCst) {
        let error = LAST_ERROR.lock().unwrap().take();
        crate::svcstate::stopped(
            &cfg,
            code,
            if code == 0 { None } else { error.as_deref() },
            std::time::SystemTime::now(),
        );
    }
    log.emit(
        Event::info(events::STOP)
            .field("exit_code", code as i64)
            .text("stopped"),
    );
    log.flush(true);
    code
}

/// The error that stopped the watcher, for `<state_dir>/watch.json`.
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
/// Set once this process holds the lock and recorded its start.
static STARTED: AtomicBool = AtomicBool::new(false);

fn note(e: &Error) -> String {
    let mut s = e.to_string();
    if matches!(e, Error::Io { source, .. } if source.kind() == std::io::ErrorKind::PermissionDenied)
        && !imagenext_core::perms::is_root()
    {
        // The foreground watcher before the service ever ran `prepare`.
        s.push_str(
            "; the service creates the state directory and cache_dir as root before it starts \
             (imagenext-watch prepare): run that once (as root) to run the watcher by hand",
        );
    }
    *LAST_ERROR.lock().unwrap() = Some(s.clone());
    s
}

fn open(cfg: &Config, log: &Logger) -> Result<Worker, i32> {
    Worker::open_rebuilding(cfg.clone(), log.clone()).map_err(|e| {
        let text = note(&e);
        if e.event().is_none() {
            log.emit(Event::error(events::FS_ERROR).err(&e).text(text));
        } else if let Some(hint) = text.strip_prefix(&format!("{e}; ")) {
            // The worker logged the error itself; add what to do.
            log.emit(Event::info("watch.hint").text(hint.to_string()));
        }
        e.exit_code()
    })
}

fn run_inner(cfg: Config, log: &Logger, stopper: &Stopper, events: &dyn EventSource) -> i32 {
    let lock = match lock_site(&cfg, log) {
        Ok(l) => l,
        Err(e @ Error::Locked { .. }) => {
            log.emit(Event::error("watch.locked").err(&e).text(note(&e)));
            return exit::LOCKED;
        }
        Err(e) => {
            let text = note(&e);
            log.emit(Event::error(events::FS_ERROR).err(&e).text(text));
            return e.exit_code();
        }
    };
    crate::svcstate::remember_failure(&cfg);
    crate::svcstate::started(&cfg, std::time::SystemTime::now());
    STARTED.store(true, Ordering::SeqCst);
    // Set here only when the caller did not set its own (tests stop without exiting).
    if stopper.exit_now.lock().unwrap().is_none() {
        let lock_path = lock.path().to_path_buf();
        let log2 = log.clone();
        *stopper.exit_now.lock().unwrap() = Some(Box::new(move || {
            log2.emit(Event::info(events::STOP).text("stopped during an inventory; it continues at the next start"));
            log2.flush(true);
            if imagenext_core::lock::read_holder(&lock_path).is_some_and(|h| h.pid == std::process::id()) {
                let _ = std::fs::remove_file(&lock_path);
            }
            std::process::exit(0);
        }));
    }
    let mut w = match open(&cfg, log) {
        Ok(w) => w,
        Err(c) => return c,
    };
    if w.stale_reason().is_some() {
        // config.stale was logged by the worker: rebuild the cache.
        drop(w);
        match reset_locked(&cfg, &lock) {
            Ok(n) => log.emit(Event::info("watch.rebuild").field("removed", n).text(format!(
                "conversion settings changed: removed {n} variants and marks; converting again"
            ))),
            Err(e) => {
                let text = note(&e);
                log.emit(Event::error(events::FS_ERROR).err(&e).text(text));
                return e.exit_code();
            }
        }
        w = match open(&cfg, log) {
            Ok(w) => w,
            Err(c) => return c,
        };
    }
    let watch = cfg.watch.clone().expect("watch settings");
    let schedule = match Schedule::new(&watch.inventory) {
        Ok(s) => s,
        Err(e) => {
            log.emit(Event::error("config").text(e));
            return exit::CONFIG;
        }
    };
    let settle = watch.settle.as_duration();

    // Notifications.
    let (tx, rx) = channel::<Msg>();
    let mut skip = vec![cfg.cache_dir.clone(), cfg.state_dir.clone()];
    if let Ok(c) = cfg.cache_dir.canonicalize() {
        skip.push(c);
    }
    let skip = Skip(skip);
    let mut notifier = match fsinfo::filesystem(&cfg.root) {
        FsKind::Network(kind) => {
            log.emit(
                Event::warn(events::WATCH_UNSUPPORTED)
                    .field("filesystem", kind.clone())
                    .text(format!(
                        "{} is on {kind}, which sends no change notifications for other machines' changes; only the inventories convert",
                        cfg.root.display()
                    )),
            );
            None
        }
        _ => match events.start(&cfg.root, skip.clone(), tx.clone()) {
            Ok(n) => {
                log.emit(Event::debug("watch.ready").text(format!(
                    "watching {} ({})",
                    cfg.root.display(),
                    n.describe()
                )));
                Some(n)
            }
            Err(e) => {
                log.emit(Event::warn(events::WATCH_UNSUPPORTED).err(&e).text(format!(
                    "cannot watch {}: {e}; only the inventories convert",
                    cfg.root.display()
                )));
                None
            }
        },
    };

    let inventory = |w: &Worker, trigger: &'static str| -> Result<(), i32> {
        stopper.busy.store(true, Ordering::SeqCst);
        if stopper.stopped() {
            return Err(exit::OK);
        }
        let started = Instant::now();
        let r = w.batch_locked(
            &lock,
            RunOptions {
                max_duration: None,
                trigger,
            },
        );
        stopper.busy.store(false, Ordering::SeqCst);
        log.flush(false);
        match r {
            Ok(s) => {
                lastrun::write(&cfg, "imagenext-watch", trigger, &s, started.elapsed());
                for e in &s.errors {
                    log.emit(Event::error(events::FS_ERROR).text(e.clone()).field("error", e.clone()));
                }
                Ok(())
            }
            Err(e) => {
                note(&e);
                log.emit(Event::error(events::FS_ERROR).err(&e));
                if e.exit_code() == exit::CONFIG {
                    Err(e.exit_code())
                } else {
                    Ok(())
                }
            }
        }
    };

    if let Err(c) = inventory(&w, "start") {
        return c;
    }
    let mut next = schedule.next_after(Instant::now());
    log.emit(Event::debug("watch.schedule").text(format!(
        "next inventory at {}",
        chrono::DateTime::<chrono::Local>::from(schedule.next_wall()).format("%Y-%m-%d %H:%M %:z")
    )));
    let mut pending = Pending::new(skip, cfg.cache_dir.is_dir());
    let mut last_minute = Instant::now();

    while !stopper.stopped() {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(m) => {
                pending.handle(m, Instant::now(), log);
                while let Ok(m) = rx.try_recv() {
                    pending.handle(m, Instant::now(), log);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {}
        }
        let now = Instant::now();
        if let Some(trigger) = pending.trigger(now, next, &cfg.cache_dir, log) {
            while rx.try_recv().is_ok() {}
            if let Err(c) = inventory(&w, trigger) {
                return c;
            }
            pending.inventory_done(cfg.cache_dir.is_dir());
            next = schedule.next_after(Instant::now());
            continue;
        }
        for p in pending.take_settled(now, settle) {
            if stopper.stopped() {
                break;
            }
            handle_path(&w, &cfg, &p, notifier.as_deref_mut(), &tx, log);
        }
        if now.duration_since(last_minute) >= Duration::from_secs(60) {
            last_minute = now;
            w.disk().check(log);
            log.flush(false);
        }
    }
    0
}

/// The changes waiting for `settle` and the inventory the loop owes, fed
/// with the notifications and the time (the loop passes `Instant::now()`).
pub(crate) struct Pending {
    paths: HashMap<PathBuf, Instant>,
    want: Option<&'static str>,
    limit_logged: u64,
    skip: Skip,
    cache_seen: bool,
}

impl Pending {
    pub(crate) fn new(skip: Skip, cache_seen: bool) -> Pending {
        Pending {
            paths: HashMap::new(),
            want: None,
            limit_logged: 0,
            skip,
            cache_seen,
        }
    }

    /// One notification: a change restarts that path's settle time.
    pub(crate) fn handle(&mut self, m: Msg, now: Instant, log: &Logger) {
        match m {
            Msg::Changed(p) => {
                if !self.skip.0.iter().any(|s| p.starts_with(s)) {
                    self.paths.insert(p, now);
                }
            }
            Msg::Rescan(why) => {
                log.emit(
                    Event::warn(events::WATCH_OVERFLOW)
                        .field("error", why.clone())
                        .text(format!(
                            "change notifications were lost ({why}); running an inventory now"
                        )),
                );
                if self.want.is_none() {
                    self.want = Some("overflow");
                }
            }
            Msg::Limit { dir, error } => {
                self.limit_logged += 1;
                if self.limit_logged <= 10 {
                    log.emit(
                        Event::warn(events::WATCH_LIMIT)
                            .field("dir", dir.display().to_string())
                            .field("error", error.clone())
                            .text(format!(
                                "cannot watch {} ({error}); the inventories cover it (Linux: raise fs.inotify.max_user_watches)",
                                dir.display()
                            )),
                    );
                } else if self.limit_logged == 11 {
                    log.emit(
                        Event::warn(events::WATCH_LIMIT).text("more directories cannot be watched; not logging each"),
                    );
                }
            }
        }
    }

    /// The inventory due now, if any: after lost notifications, a burst of
    /// changes, `cache_dir` vanishing (a deploy with `rsync --delete`), or
    /// the schedule (`next`). Clears the pending changes when one is due.
    pub(crate) fn trigger(
        &mut self,
        now: Instant,
        next: Instant,
        cache_dir: &Path,
        log: &Logger,
    ) -> Option<&'static str> {
        if self.paths.len() > BURST && self.want.is_none() {
            self.want = Some("burst");
        }
        let cache_now = cache_dir.is_dir();
        if self.cache_seen && !cache_now && self.want.is_none() {
            log.emit(Event::warn("watch.cache_gone").text(format!(
                "{} vanished (a deploy that deletes it?); converting everything again",
                cache_dir.display()
            )));
            self.want = Some("burst");
        }
        self.cache_seen = cache_now || self.want.is_some();
        if now >= next && self.want.is_none() {
            self.want = Some("schedule");
        }
        let t = self.want.take();
        if t.is_some() {
            self.paths.clear();
        }
        t
    }

    /// After an inventory: whether `cache_dir` exists now.
    pub(crate) fn inventory_done(&mut self, cache_now: bool) {
        self.cache_seen = cache_now;
    }

    /// Removes and returns the paths unchanged for `settle`.
    pub(crate) fn take_settled(&mut self, now: Instant, settle: Duration) -> Vec<PathBuf> {
        let mut ready: Vec<PathBuf> = self
            .paths
            .iter()
            .filter(|(_, t)| now.duration_since(**t) >= settle)
            .map(|(p, _)| p.clone())
            .collect();
        ready.sort();
        for p in &ready {
            self.paths.remove(p);
        }
        ready
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.paths.len()
    }
}

/// One settled path: convert, remove, or walk a new directory.
fn handle_path(
    w: &Worker,
    cfg: &Config,
    p: &Path,
    notifier: Option<&mut (dyn Watching + 'static)>,
    tx: &Sender<Msg>,
    log: &Logger,
) {
    let Ok(rel) = RelPath::from_file(&cfg.root, p) else {
        return;
    };
    match std::fs::symlink_metadata(p) {
        Ok(md) if md.is_dir() => {
            // A directory appeared (or was moved in): watch it, convert what is in it.
            if let Some(n) = notifier {
                n.add_tree(p, tx);
            }
            let scope = imagenext_core::Scope::new(cfg);
            let mut list = Vec::new();
            imagenext_cli::status::walk(cfg, &scope, p, rel.as_str(), &mut |r, _| list.push(r.clone()));
            for r in list {
                convert(w, &r, log);
            }
        }
        Ok(_) => convert(w, &rel, log),
        Err(_) => {
            // Gone: an original (its variants go), or a directory (its variants go).
            if cfg.is_image_extension(rel.extension().unwrap_or("")) {
                convert(w, &rel, log);
            }
            let cache_sub = cfg.cache_dir.join(rel.as_str());
            if cache_sub.is_dir() {
                for r in originals_in_cache(&cache_sub, rel.as_str(), cfg) {
                    convert(w, &r, log);
                }
                remove_empty_dirs(&cache_sub);
            }
        }
    }
}

fn convert(w: &Worker, rel: &RelPath, log: &Logger) {
    if let Err(e) = w.convert(rel) {
        log.emit(Event::error(events::FS_ERROR).path(rel).err(&e));
    }
}

/// Originals whose variants or marks lie under `dir` (a subtree of the cache).
#[allow(clippy::only_used_in_recursion)]
fn originals_in_cache(dir: &Path, rel_dir: &str, cfg: &Config) -> Vec<RelPath> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let rel = format!("{rel_dir}/{name}");
        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            out.extend(originals_in_cache(&e.path(), &rel, cfg));
            continue;
        }
        let stem = name.strip_suffix(".none").unwrap_or(&name);
        if let Some(orig) = stem.strip_suffix(".webp").or_else(|| stem.strip_suffix(".avif")) {
            if let Ok(r) = RelPath::parse(&format!("{rel_dir}/{orig}")) {
                if !out.contains(&r) {
                    out.push(r);
                }
            }
        }
    }
    out
}

/// Removes the empty directories left in the cache by a removed directory.
fn remove_empty_dirs(dir: &Path) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                remove_empty_dirs(&e.path());
            }
        }
    }
    let _ = std::fs::remove_dir(dir);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{fixture, wait_for, Site};
    use imagenext_core::log::{LogFormat, LogLevel};
    use imagenext_core::Format;

    fn memlog() -> (Logger, Arc<Mutex<Vec<String>>>) {
        Logger::memory("watch", LogLevel::Debug, LogFormat::Text)
    }

    fn logged(lines: &Arc<Mutex<Vec<String>>>, what: &str) -> usize {
        lines.lock().unwrap().iter().filter(|l| l.contains(what)).count()
    }

    fn changed(p: &str) -> Msg {
        Msg::Changed(PathBuf::from(p))
    }

    // ---- Pending: coalescing and the inventories the loop owes ----

    #[test]
    fn a_change_waits_for_settle_and_restarts_it() {
        let (log, _) = memlog();
        let mut p = Pending::new(Skip(vec![PathBuf::from("/r/imagenext")]), true);
        let t0 = Instant::now();
        let s = Duration::from_secs(2);
        p.handle(changed("/r/a.jpg"), t0, &log);
        p.handle(changed("/r/b.jpg"), t0 + Duration::from_secs(1), &log);
        // a.jpg written again: its settle time starts over.
        p.handle(changed("/r/a.jpg"), t0 + Duration::from_millis(1500), &log);
        // The cache below the root is not followed.
        p.handle(changed("/r/imagenext/a.jpg.webp"), t0, &log);
        assert_eq!(p.len(), 2);
        assert!(p.take_settled(t0 + Duration::from_millis(2999), s).is_empty());
        assert_eq!(
            p.take_settled(t0 + Duration::from_secs(3), s),
            vec![PathBuf::from("/r/b.jpg")]
        );
        assert_eq!(
            p.take_settled(t0 + Duration::from_millis(3500), s),
            vec![PathBuf::from("/r/a.jpg")]
        );
        assert_eq!(p.len(), 0);
        // Several settled at once come out sorted, each once.
        for n in ["/r/z.png", "/r/c.png", "/r/c.png"] {
            p.handle(changed(n), t0, &log);
        }
        assert_eq!(
            p.take_settled(t0, Duration::ZERO),
            vec![PathBuf::from("/r/c.png"), PathBuf::from("/r/z.png")]
        );
    }

    #[test]
    fn inventories_owed_and_their_order() {
        let (log, lines) = memlog();
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        std::fs::create_dir(&cache).unwrap();
        let t0 = Instant::now();
        let later = t0 + Duration::from_secs(3600);
        let mut p = Pending::new(Skip(vec![]), true);
        assert_eq!(p.trigger(t0, later, &cache, &log), None);
        // Schedule due.
        p.handle(changed("/r/a.jpg"), t0, &log);
        assert_eq!(p.trigger(later, later, &cache, &log), Some("schedule"));
        assert_eq!(p.len(), 0, "an inventory replaces the pending changes");
        // Lost notifications win over the schedule, and a second loss changes nothing.
        p.handle(Msg::Rescan("queue overflow".into()), t0, &log);
        p.handle(Msg::Rescan("again".into()), t0, &log);
        assert_eq!(logged(&lines, "watch.overflow"), 2);
        assert_eq!(p.trigger(later, later, &cache, &log), Some("overflow"));
        assert_eq!(p.trigger(t0, later, &cache, &log), None);
        // A burst: more than BURST changes become one inventory.
        for i in 0..=BURST {
            p.handle(Msg::Changed(PathBuf::from(format!("/r/{i}.jpg"))), t0, &log);
        }
        assert_eq!(p.trigger(t0, later, &cache, &log), Some("burst"));
        assert_eq!(p.len(), 0);
        // Exactly BURST is not a burst.
        for i in 0..BURST {
            p.handle(Msg::Changed(PathBuf::from(format!("/r/{i}.jpg"))), t0, &log);
        }
        assert_eq!(p.trigger(t0, later, &cache, &log), None);
    }

    #[test]
    fn a_vanished_cache_runs_one_inventory() {
        let (log, lines) = memlog();
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let t0 = Instant::now();
        let later = t0 + Duration::from_secs(3600);
        // Never seen: nothing to rebuild.
        let mut p = Pending::new(Skip(vec![]), false);
        assert_eq!(p.trigger(t0, later, &cache, &log), None);
        std::fs::create_dir(&cache).unwrap();
        assert_eq!(p.trigger(t0, later, &cache, &log), None);
        std::fs::remove_dir(&cache).unwrap();
        assert_eq!(p.trigger(t0, later, &cache, &log), Some("burst"));
        assert_eq!(logged(&lines, "watch.cache_gone"), 1);
        // The inventory did not create it (nothing to convert): not again.
        p.inventory_done(false);
        assert_eq!(p.trigger(t0, later, &cache, &log), None);
        assert_eq!(logged(&lines, "watch.cache_gone"), 1);
        // Already owing an inventory: the vanished cache adds no second one.
        std::fs::create_dir(&cache).unwrap();
        p.inventory_done(true);
        std::fs::remove_dir(&cache).unwrap();
        p.handle(Msg::Rescan("x".into()), t0, &log);
        assert_eq!(p.trigger(t0, later, &cache, &log), Some("overflow"));
        assert_eq!(logged(&lines, "watch.cache_gone"), 1);
    }

    #[test]
    fn watch_limit_is_logged_ten_times_then_once() {
        let (log, lines) = memlog();
        let mut p = Pending::new(Skip(vec![]), false);
        for i in 0..25 {
            p.handle(
                Msg::Limit {
                    dir: PathBuf::from(format!("/r/d{i}")),
                    error: "No space left on device".into(),
                },
                Instant::now(),
                &log,
            );
        }
        log.flush(true);
        // The logger folds repeats; what matters is which directories are named.
        assert!(logged(&lines, "/r/d0 ") >= 1, "{:?}", lines.lock().unwrap());
        assert_eq!(logged(&lines, "not logging each"), 1);
        assert_eq!(logged(&lines, "/r/d10"), 0);
        assert_eq!(logged(&lines, "/r/d24"), 0);
        assert_eq!(p.limit_logged, 25);
        assert_eq!(
            p.trigger(
                Instant::now(),
                Instant::now() + Duration::from_secs(9),
                Path::new("/nonexistent"),
                &log
            ),
            None
        );
    }

    // ---- handle_path: one settled path against a real worker ----

    #[derive(Default)]
    struct FakeWatch {
        added: Vec<PathBuf>,
    }

    impl Watching for FakeWatch {
        fn add_tree(&mut self, dir: &Path, _tx: &Sender<Msg>) {
            self.added.push(dir.to_path_buf());
        }
        fn describe(&self) -> &'static str {
            "fake"
        }
    }

    fn worker(site: &Site) -> (Worker, Config) {
        let cfg = site.config();
        (Worker::open(cfg.clone()).unwrap(), cfg)
    }

    fn webp(cfg: &Config, rel: &str) -> PathBuf {
        RelPath::parse(rel).unwrap().variant_path(&cfg.cache_dir, Format::Webp)
    }

    #[test]
    fn created_replaced_and_deleted_originals() {
        let site = Site::new("");
        let (w, cfg) = worker(&site);
        let (log, _) = memlog();
        let (tx, _rx) = channel();
        let a = site.root.join("img/a.jpg");
        handle_path(&w, &cfg, &a, None, &tx, &log);
        let v = webp(&cfg, "img/a.jpg");
        assert!(v.exists());
        // Replaced by another image (rename over it): the variant follows.
        let first = std::fs::read(&v).unwrap();
        let tmp = site.root.join("img/.a.jpg.tmp");
        std::fs::copy(fixture("medium-512x512.jpg"), &tmp).unwrap();
        let t = std::time::SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&tmp)
            .unwrap()
            .set_modified(t)
            .unwrap();
        std::fs::rename(&tmp, &a).unwrap();
        handle_path(&w, &cfg, &a, None, &tx, &log);
        assert_ne!(std::fs::read(&v).unwrap(), first);
        assert_eq!(
            std::fs::metadata(&v).unwrap().modified().unwrap(),
            std::fs::metadata(&a).unwrap().modified().unwrap()
        );
        // Deleted: its variant goes.
        std::fs::remove_file(&a).unwrap();
        handle_path(&w, &cfg, &a, None, &tx, &log);
        assert!(!v.exists());
        // Not an image, or outside the root: nothing happens.
        std::fs::write(site.root.join("index.html"), "x").unwrap();
        handle_path(&w, &cfg, &site.root.join("index.html"), None, &tx, &log);
        handle_path(&w, &cfg, Path::new("/elsewhere/x.jpg"), None, &tx, &log);
        assert!(!cfg.cache_dir.join("index.html.webp").exists());
    }

    #[test]
    fn directories_moved_in_and_removed() {
        let site = Site::new("");
        let (w, cfg) = worker(&site);
        let (log, _) = memlog();
        let (tx, _rx) = channel();
        let mut fake = FakeWatch::default();
        // A directory moved in: watched, and everything in it converted.
        let incoming = site.dir.path().join("incoming");
        std::fs::create_dir_all(incoming.join("deep")).unwrap();
        std::fs::copy(fixture("small-128x128.jpg"), incoming.join("x.jpg")).unwrap();
        std::fs::copy(fixture("logo.png"), incoming.join("deep/y.png")).unwrap();
        let gallery = site.root.join("gallery");
        std::fs::rename(&incoming, &gallery).unwrap();
        handle_path(&w, &cfg, &gallery, Some(&mut fake), &tx, &log);
        assert_eq!(fake.added, vec![gallery.clone()]);
        for rel in ["gallery/x.jpg", "gallery/deep/y.png"] {
            let rel = RelPath::parse(rel).unwrap();
            assert!(
                rel.variant_path(&cfg.cache_dir, Format::Webp).exists()
                    || rel.mark_path(&cfg.cache_dir, Format::Webp).exists(),
                "{rel}"
            );
        }
        // The directory removed: its variants, marks and the emptied cache directories go.
        std::fs::remove_dir_all(&gallery).unwrap();
        handle_path(&w, &cfg, &gallery, Some(&mut fake), &tx, &log);
        assert!(!cfg.cache_dir.join("gallery").exists());
        assert_eq!(fake.added.len(), 1, "a removed directory is not watched");
        // Other variants stay.
        handle_path(&w, &cfg, &site.root.join("img/b.png"), None, &tx, &log);
        assert!(cfg.cache_dir.join("img").exists());
    }

    #[test]
    fn originals_found_from_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let c = dir.path();
        std::fs::create_dir_all(c.join("sub/deeper")).unwrap();
        for f in [
            "a.jpg.webp",
            "a.jpg.avif.none",
            "b.png.avif",
            "notes.txt",
            "sub/deeper/c.gif.webp.none",
        ] {
            std::fs::write(c.join(f), "").unwrap();
        }
        let site = Site::new("");
        let mut got: Vec<String> = originals_in_cache(c, "img", &site.config())
            .into_iter()
            .map(|r| r.as_str().to_string())
            .collect();
        got.sort();
        assert_eq!(got, vec!["img/a.jpg", "img/b.png", "img/sub/deeper/c.gif"]);
        assert!(originals_in_cache(&c.join("missing"), "x", &site.config()).is_empty());
    }

    #[test]
    fn only_empty_cache_directories_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("gone");
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        std::fs::create_dir_all(d.join("kept")).unwrap();
        std::fs::write(d.join("kept/x.webp"), "").unwrap();
        remove_empty_dirs(&d);
        assert!(!d.join("a").exists());
        assert!(d.join("kept/x.webp").exists());
        remove_empty_dirs(&dir.path().join("never-there"));
    }

    // ---- The whole loop, with notifications sent by the test ----

    /// Only one watcher at a time: `run_with` keeps its state in statics.
    static SERIAL: Mutex<()> = Mutex::new(());

    #[derive(Clone, Default)]
    struct FakeEvents {
        tx: Arc<Mutex<Option<Sender<Msg>>>>,
        refuse: bool,
    }

    impl EventSource for FakeEvents {
        fn start(&self, _root: &Path, _skip: Skip, tx: Sender<Msg>) -> Result<Box<dyn Watching>, String> {
            if self.refuse {
                return Err("no notifications here".into());
            }
            *self.tx.lock().unwrap() = Some(tx);
            Ok(Box::new(FakeWatch::default()))
        }
    }

    impl FakeEvents {
        fn send(&self, m: Msg) {
            self.tx.lock().unwrap().as_ref().expect("started").send(m).unwrap();
        }
    }

    struct Running {
        stopper: Stopper,
        handle: std::thread::JoinHandle<i32>,
        lines: Arc<Mutex<Vec<String>>>,
    }

    fn start(site: &Site, events: FakeEvents) -> Running {
        let (log, lines) = memlog();
        let stopper = Stopper::default();
        // A stop during an inventory must not end the test process.
        *stopper.exit_now.lock().unwrap() = Some(Box::new(|| {}));
        let s2 = stopper.clone();
        let (cfg, path) = (site.config(), site.toml.clone());
        let handle = std::thread::spawn(move || run_with(cfg, &path, log, s2, "test", &events));
        Running { stopper, handle, lines }
    }

    impl Running {
        fn stop(self) -> (i32, Arc<Mutex<Vec<String>>>) {
            self.stopper.request();
            (self.handle.join().unwrap(), self.lines)
        }
        fn logged(&self, what: &str) -> usize {
            logged(&self.lines, what)
        }
    }

    fn last_trigger(cfg: &Config) -> Option<String> {
        lastrun::read(cfg).and_then(|v| v["trigger"].as_str().map(String::from))
    }

    #[test]
    fn the_watcher_converts_on_notifications_and_inventories() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let site = Site::new("");
        let cfg = site.config();
        let events = FakeEvents::default();
        let r = start(&site, events.clone());
        wait_for("the start inventory", || last_trigger(&cfg).as_deref() == Some("start"));
        assert!(webp(&cfg, "img/a.jpg").exists());
        let w = crate::svcstate::read(&cfg).unwrap();
        assert_eq!(w["pid"], std::process::id());
        assert!(w["stopped"].is_null());
        wait_for("watch.ready", || r.logged("watch.ready") == 1);
        assert!(r.logged("(fake)") >= 1);

        // A new original, announced by a notification.
        let c = site.root.join("img/c.jpg");
        std::fs::copy(fixture("marker-80x48.jpg"), &c).unwrap();
        events.send(Msg::Changed(c.clone()));
        wait_for("c.jpg converted", || {
            webp(&cfg, "img/c.jpg").exists()
                || RelPath::parse("img/c.jpg")
                    .unwrap()
                    .mark_path(&cfg.cache_dir, Format::Webp)
                    .exists()
        });
        // Deleted.
        std::fs::remove_file(&c).unwrap();
        events.send(Msg::Changed(c));
        wait_for("c.jpg removed", || {
            !webp(&cfg, "img/c.jpg").exists()
                && !RelPath::parse("img/c.jpg")
                    .unwrap()
                    .mark_path(&cfg.cache_dir, Format::Webp)
                    .exists()
        });
        // Lost notifications: an inventory.
        events.send(Msg::Rescan("queue overflow".into()));
        wait_for("overflow inventory", || {
            last_trigger(&cfg).as_deref() == Some("overflow")
        });
        // The cache deleted by a deploy: everything converted again.
        std::fs::remove_dir_all(&cfg.cache_dir).unwrap();
        wait_for("cache rebuilt", || last_trigger(&cfg).as_deref() == Some("burst"));
        assert!(webp(&cfg, "img/a.jpg").exists());
        assert_eq!(r.logged("watch.cache_gone"), 1);

        let (code, lines) = r.stop();
        assert_eq!(code, 0);
        let w = crate::svcstate::read(&cfg).unwrap();
        assert_eq!(w["stopped"]["exit_code"], 0);
        assert!(w["stopped"]["error"].is_null());
        assert_eq!(logged(&lines, "stopped"), 1);
        assert!(!imagenext_worker::worker_lock_path(&cfg).exists());
    }

    #[test]
    fn without_notifications_the_inventories_still_convert() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let site = Site::new("");
        let cfg = site.config();
        let r = start(
            &site,
            FakeEvents {
                refuse: true,
                ..Default::default()
            },
        );
        wait_for("the start inventory", || last_trigger(&cfg).as_deref() == Some("start"));
        assert!(webp(&cfg, "img/a.jpg").exists());
        wait_for("watch.unsupported", || r.logged("watch.unsupported") == 1);
        assert!(r.logged("only the inventories convert") >= 1);
        assert_eq!(r.stop().0, 0);
    }

    #[test]
    fn a_second_watcher_finds_the_lock_and_leaves_the_record_alone() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let site = Site::new("");
        let cfg = site.config();
        std::fs::create_dir_all(&cfg.state_dir).unwrap();
        let _held = lock_site(&cfg, &Logger::null()).unwrap();
        crate::svcstate::started(&cfg, std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(5));
        let before = std::fs::read_to_string(cfg.state_dir.join(crate::svcstate::FILE_NAME)).unwrap();
        let (code, lines) = start(&site, FakeEvents::default()).stop();
        assert_eq!(code, exit::LOCKED);
        assert_eq!(logged(&lines, "watch.locked"), 1);
        let after = std::fs::read_to_string(cfg.state_dir.join(crate::svcstate::FILE_NAME)).unwrap();
        assert_eq!(before, after);
    }

    #[test]
    fn changed_conversion_settings_rebuild_the_cache_at_start() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let site = Site::new("");
        let cfg = site.config();
        let r = start(&site, FakeEvents::default());
        wait_for("the start inventory", || last_trigger(&cfg).as_deref() == Some("start"));
        assert_eq!(r.stop().0, 0);
        assert!(webp(&cfg, "img/a.jpg").exists());

        site.write_config("policy = \"avif\"");
        let cfg = site.config();
        std::fs::remove_file(cfg.state_dir.join(lastrun::FILE_NAME)).unwrap();
        let r = start(&site, FakeEvents::default());
        wait_for("the start inventory", || last_trigger(&cfg).as_deref() == Some("start"));
        assert_eq!(r.logged("watch.rebuild"), 1);
        assert!(
            !webp(&cfg, "img/a.jpg").exists(),
            "the WebP of the old policy was removed"
        );
        let avif = RelPath::parse("img/a.jpg").unwrap();
        assert!(
            avif.variant_path(&cfg.cache_dir, Format::Avif).exists()
                || avif.mark_path(&cfg.cache_dir, Format::Avif).exists()
        );
        let (code, _) = r.stop();
        assert_eq!(code, 0);
        // Starts are kept for status.
        let w = crate::svcstate::read(&cfg).unwrap();
        assert_eq!(w["starts"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_stop_requested_during_an_inventory_ends_it_at_once() {
        let s = Stopper::default();
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let h2 = hits.clone();
        *s.exit_now.lock().unwrap() = Some(Box::new(move || {
            h2.fetch_add(1, Ordering::SeqCst);
        }));
        s.request();
        assert!(s.stopped());
        assert_eq!(hits.load(Ordering::SeqCst), 0, "idle: the loop ends by itself");
        s.busy.store(true, Ordering::SeqCst);
        s.request();
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }
}
