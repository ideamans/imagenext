//! The daemon's state and the serve decision for one request.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::SystemTime;

use http::{Response, StatusCode};
use imagenext_core::decide::variant_is_current;
use imagenext_core::log::{events, Event, LogLevel};
use imagenext_core::{effective, Action, Config, Decider, Error, FileStat, Fs, Logger, MetaStore, RelPath, Scope};
use imagenext_worker::Worker;

use crate::body::{AfterResponse, RespBody};
use crate::files::{self, Conditional, Extra};
use crate::pool::Pool;
use crate::proxy::Proxy;

static FS: Fs = Fs;

/// The worker and its records, replaced when another process resets the
/// cache (`imagenext-batch reset` removes `settings` and `records/`: a
/// process that keeps the old LMDB file open would read the deleted records
/// for ever).
pub struct Engine {
    /// `None` when the cache has a layout this package does not know
    /// (`layout_error`: serve originals, convert nothing), or while the worker
    /// is being reopened (files only, no conversion).
    pub worker: Option<Worker>,
    pub layout_error: Option<String>,
    sig: Sig,
}

/// What identifies the state the worker opened.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Sig {
    records: Option<(Option<u64>, Option<u64>)>,
    /// `settings` is written once by the opener: a reset followed by another
    /// opener within a second still changes its inode or time, even where the
    /// file system hands the records' inode out again.
    settings: Option<FileStat>,
}

impl Sig {
    fn of(cfg: &Config) -> Sig {
        Sig {
            records: FileStat::of(&cfg.state_dir.join("records").join("data.mdb")).map(|s| (s.inode, s.device)),
            settings: FileStat::of(&imagenext_core::settings::settings_path(&cfg.state_dir)),
        }
    }
}

impl Engine {
    fn open(cfg: &Config, log: &Logger) -> Result<Engine, Error> {
        let (worker, layout_error) = match open_worker(cfg, log) {
            Ok(w) => (Some(w), None),
            Err(e @ Error::CacheLayout { .. }) => (None, Some(e.to_string())),
            Err(e) => return Err(e),
        };
        Ok(Engine {
            worker,
            layout_error,
            sig: Sig::of(cfg),
        })
    }

    fn placeholder(cfg: &Config) -> Engine {
        Engine {
            worker: None,
            layout_error: None,
            sig: Sig::of(cfg),
        }
    }
}

pub struct App {
    pub cfg: &'static Config,
    pub log: Logger,
    engine: RwLock<Arc<Engine>>,
    /// Unix second of the last look at the state directory.
    checked: AtomicU64,
    reopening: AtomicBool,
    scope: Scope,
    pool: OnceLock<Pool>,
    pub proxy: Option<Proxy>,
    root_canonical: PathBuf,
}

/// How the request reached the decision (proxy mode adds the origin's part).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OriginNote {
    /// Local mode.
    None,
    /// The copy was fresh: the origin was not asked.
    Fresh,
    /// Fetched now (first request or changed).
    Fetched,
    /// Revalidated now: `304`.
    Revalidated,
    /// The origin failed (now or within `error_cache`): the copy is served.
    Error,
}

impl OriginNote {
    fn text(self) -> Option<&'static str> {
        match self {
            OriginNote::None => None,
            OriginNote::Fresh => Some("origin=fresh"),
            OriginNote::Fetched => Some("origin=fetched"),
            OriginNote::Revalidated => Some("origin=revalidated"),
            OriginNote::Error => Some("origin=error"),
        }
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl App {
    /// Opens the worker (refusing a state directory of another cache,
    /// resetting a cache built with other conversion settings), writes
    /// `effective.toml` and starts the conversion threads. The returned app
    /// lives as long as the process.
    pub fn start(cfg: Config, log: Logger) -> Result<&'static App, Error> {
        let cfg: &'static Config = Box::leak(Box::new(cfg));
        if cfg.server.as_ref().is_some_and(|s| s.origin.is_some()) && !cfg.root.exists() {
            // Proxy mode: `prepare` normally creates it; as the service user we
            // can when the site's directory is ours.
            imagenext_core::perms::create_dir_all(&cfg.root, &imagenext_core::perms::Perms::cache(cfg)?)?;
        }
        let engine = Engine::open(cfg, &log)?;
        if let Err(e) = effective::write(cfg) {
            log.emit(
                Event::warn(events::FS_ERROR)
                    .err(&e)
                    .text("could not write effective.toml"),
            );
        }
        let root_canonical = cfg.root.canonicalize().unwrap_or_else(|_| cfg.root.clone());
        let proxy = match cfg.server.as_ref().and_then(|s| s.origin.as_ref()) {
            Some(_) => Some(Proxy::new(cfg)?),
            None => None,
        };
        let app: &'static App = Box::leak(Box::new(App {
            cfg,
            log,
            engine: RwLock::new(Arc::new(engine)),
            checked: AtomicU64::new(unix_now()),
            reopening: AtomicBool::new(false),
            scope: Scope::new(cfg),
            pool: OnceLock::new(),
            proxy,
            root_canonical,
        }));
        let convert: crate::pool::Convert = Arc::new(move |rel: &RelPath| app.convert_now(rel));
        let _ = app.pool.set(Pool::start(convert, cfg.jobs));
        Ok(app)
    }

    pub fn pool(&self) -> Option<&Pool> {
        self.pool.get()
    }

    /// The current worker. Once a second, looks whether `settings` or the
    /// records were replaced (a reset by another process) and reopens them.
    pub fn engine(&'static self) -> Arc<Engine> {
        let now = unix_now();
        if self.checked.swap(now, Ordering::Relaxed) != now && !self.reopening.load(Ordering::Relaxed) {
            let cur = self.engine.read().unwrap().clone();
            if (cur.worker.is_some() || cur.layout_error.is_some()) && Sig::of(self.cfg) != cur.sig {
                drop(cur);
                self.reopen();
            }
        }
        self.engine.read().unwrap().clone()
    }

    /// Serves from the files (no conversion) while the old worker is released
    /// and a new one is opened in the background (LMDB allows one environment
    /// per path and process).
    fn reopen(&'static self) {
        if self.reopening.swap(true, Ordering::SeqCst) {
            return;
        }
        let old = std::mem::replace(
            &mut *self.engine.write().unwrap(),
            Arc::new(Engine::placeholder(self.cfg)),
        );
        let spawned = std::thread::Builder::new().name("reopen".into()).spawn(move || {
            let mut old = old;
            // Requests and conversions in progress still hold it.
            for _ in 0..3000 {
                match Arc::try_unwrap(old) {
                    Ok(e) => {
                        drop(e);
                        break;
                    }
                    Err(o) => {
                        old = o;
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                }
            }
            match Engine::open(self.cfg, &self.log) {
                Ok(e) => {
                    self.log.emit(
                        Event::info("store.reopen")
                            .text("the state directory was replaced (reset): settings and records reopened"),
                    );
                    *self.engine.write().unwrap() = Arc::new(e);
                }
                Err(e) => self
                    .log
                    .emit(Event::error(e.event().unwrap_or(events::STORE_ERROR)).err(&e)),
            }
            self.reopening.store(false, Ordering::SeqCst);
        });
        if spawned.is_err() {
            self.reopening.store(false, Ordering::SeqCst);
        }
    }

    /// Looks at the state directory now and waits until a reopen it starts
    /// has finished (tests; requests look once a second by themselves).
    pub fn refresh(&'static self) {
        self.checked.store(0, Ordering::Relaxed);
        let _ = self.engine();
        while self.reopening.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// For the conversion threads.
    fn convert_now(&'static self, rel: &RelPath) {
        let eng = self.engine();
        let Some(w) = &eng.worker else { return };
        if let Err(e) = w.convert_now(rel) {
            self.log
                .emit(Event::error(e.event().unwrap_or(events::FS_ERROR)).path(rel).err(&e));
        }
    }

    pub fn is_candidate(&self, rel: &RelPath) -> bool {
        self.scope.contains(rel)
    }

    fn decide(&self, eng: &Engine, rel: &RelPath, accept: Option<&str>) -> Action {
        let decider: Decider<'_, MetaStore, Fs> =
            Decider::new(self.cfg, eng.worker.as_ref().and_then(|w| w.meta()), &FS);
        let (action, err) = decider.decide_reporting(rel, accept);
        if let Some(e) = err {
            self.log.emit(Event::error(events::STORE_ERROR).err(&e));
        }
        match action {
            // Unknown cache layout: originals only, no conversion.
            Action::Variant { .. } | Action::Original { .. } if eng.layout_error.is_some() => Action::Original {
                convert: false,
                vary: false,
            },
            a => a,
        }
    }

    /// `GET /_imagenext/health`: `200 ok` when the cache and the records are usable.
    pub fn health(&'static self, head: bool) -> Response<RespBody> {
        let eng = self.engine();
        let mut problems = Vec::new();
        if let Some(e) = &eng.layout_error {
            problems.push(format!("cache: {e}"));
        }
        if !self.cfg.cache_dir.is_dir() {
            problems.push(format!("cache: {} is missing", self.cfg.cache_dir.display()));
        }
        match imagenext_core::settings::check(self.cfg) {
            Ok(_) => {}
            Err(e) => problems.push(format!("state: {e}")),
        }
        if let Some(why) = eng.worker.as_ref().and_then(|w| w.records_unavailable()) {
            problems.push(format!("records: {why}"));
        }
        if problems.is_empty() {
            files::text(StatusCode::OK, "ok", head)
        } else {
            files::text(StatusCode::SERVICE_UNAVAILABLE, &problems.join("\n"), head)
        }
    }

    /// Serves `rel` from `root` / `cache_dir` (blocking: `stat`, `open`).
    /// `request_id`: for the debug log.
    pub fn serve(
        &'static self,
        rel: &RelPath,
        accept: Option<&str>,
        cond: &Conditional,
        note: OriginNote,
        request_id: Option<&str>,
    ) -> Response<RespBody> {
        let eng = self.engine();
        let action = self.decide(&eng, rel, accept);
        let in_scope = matches!(action, Action::Variant { .. } | Action::Original { .. });
        // min_free: checked once every 100 image requests.
        let space_ok = !in_scope || eng.worker.as_ref().is_some_and(|w| w.disk().tick(&self.log));
        let resp = self.respond(&eng, rel, action, cond, note, space_ok);
        if self.log.enabled(LogLevel::Debug) {
            let decision = resp
                .headers()
                .get("x-imagenext-decision")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            let mut ev = Event::debug(events::SERVE_DECISION)
                .path(rel)
                .field("decision", decision.clone())
                .field("status", resp.status().as_u16() as u64)
                .text(format!("{rel} {decision} {}", resp.status().as_u16()));
            if let Some(id) = request_id {
                ev = ev.field("request_id", id.to_string());
            }
            self.log.emit(ev);
        }
        strip_internal(resp, self.cfg.debug_header)
    }

    fn respond(
        &'static self,
        eng: &Engine,
        rel: &RelPath,
        action: Action,
        cond: &Conditional,
        note: OriginNote,
        space_ok: bool,
    ) -> Response<RespBody> {
        let original_type = || files::content_type(base_name(rel));
        match action {
            Action::BadPath(_) => decision(
                files::text(StatusCode::BAD_REQUEST, "bad request", cond.head),
                "bad-path",
            ),
            Action::NotFound => decision(files::text(StatusCode::NOT_FOUND, "not found", cond.head), "not-found"),
            Action::Pass => self.serve_pass(rel, cond, note),
            Action::Variant {
                path,
                format,
                original,
                convert,
            } => match open_current(&path, &original) {
                Some((file, md)) => {
                    // Another wanted format is not known yet (or the cache is stale):
                    // convert after the response too, and send the short cache.
                    let start = convert && space_ok && eng.worker.is_some();
                    let mut after: Option<AfterResponse> = None;
                    let mut debug = format!("variant={}", format.extension());
                    if start {
                        let rel = rel.clone();
                        let app: &'static App = self;
                        after = Some(Box::new(move || {
                            if let Some(p) = app.pool() {
                                p.enqueue(rel);
                            }
                        }));
                        debug.push_str("; converting");
                    }
                    let class = if convert {
                        imagenext_core::CacheClass::Short
                    } else {
                        imagenext_core::CacheClass::Long
                    };
                    let extra = Extra {
                        content_type: format.content_type().to_string(),
                        vary: true,
                        cache_control: self.cfg.cache_control(class),
                        debug: Some(with_note(debug, note)),
                    };
                    let d = format!("variant-{}", format.extension());
                    decision(files::respond(file, &md, cond, &extra, after), &d)
                }
                // Deleted, or made from an older original (a wrong record).
                None => self.respond(eng, rel, Action::stale_variant(), cond, note, space_ok),
            },
            Action::Original { convert, vary } => {
                let source = rel.source_path(&self.cfg.root);
                let (file, md) = match open(&source) {
                    Some(x) => x,
                    None => return decision(files::text(StatusCode::NOT_FOUND, "not found", cond.head), "not-found"),
                };
                let mut after: Option<AfterResponse> = None;
                let (debug, d) = if eng.layout_error.is_some() {
                    ("original; reason=cache-layout".to_string(), "original")
                } else if convert && eng.worker.is_none() {
                    ("original; reason=not-converted-yet; reopening".to_string(), "original")
                } else if convert {
                    if !space_ok {
                        ("original; reason=not-converted-yet; disk-low".to_string(), "original")
                    } else {
                        let rel = rel.clone();
                        let app: &'static App = self;
                        after = Some(Box::new(move || {
                            if let Some(p) = app.pool() {
                                p.enqueue(rel);
                            }
                        }));
                        (
                            "original; reason=not-converted-yet; converting".to_string(),
                            "original-converting",
                        )
                    }
                } else if vary {
                    ("original; reason=not-accepted".to_string(), "original")
                } else {
                    ("original; reason=rejected".to_string(), "original")
                };
                let class = if convert {
                    imagenext_core::CacheClass::Short
                } else {
                    imagenext_core::CacheClass::Long
                };
                let extra = Extra {
                    content_type: original_type().to_string(),
                    vary,
                    cache_control: self.cfg.cache_control(class),
                    debug: Some(with_note(debug, note)),
                };
                decision(files::respond(file, &md, cond, &extra, after), d)
            }
        }
    }

    /// Something not converted: served as a plain static file from `root`
    /// (local mode). Hidden files, directories and anything resolving outside
    /// the root are not served.
    fn serve_pass(&self, rel: &RelPath, cond: &Conditional, note: OriginNote) -> Response<RespBody> {
        let not_found = || decision(files::text(StatusCode::NOT_FOUND, "not found", cond.head), "pass");
        if rel.as_str().split('/').any(|s| s.starts_with('.')) {
            return not_found();
        }
        let path = rel.source_path(&self.cfg.root);
        let Ok(real) = path.canonicalize() else {
            return not_found();
        };
        // The resolved path, not only the spelling, must hold no hidden segment: a short name (`GIT~1` on
        // Windows) or a link inside the root can reach `.git` without spelling it.
        let hidden = real.strip_prefix(&self.root_canonical).map_or(true, |r| {
            r.components()
                .any(|c| c.as_os_str().to_str().is_none_or(|s| s.starts_with('.')))
        });
        let inside = !hidden
            && real.starts_with(&self.root_canonical)
            && [&self.cfg.cache_dir, &self.cfg.state_dir]
                .iter()
                .all(|d| d.canonicalize().map_or(true, |d| !real.starts_with(d)));
        if !inside {
            return not_found();
        }
        let Some((file, md)) = open(&real) else {
            return not_found();
        };
        let extra = Extra {
            content_type: files::content_type(base_name(rel)).to_string(),
            vary: false,
            cache_control: None,
            debug: Some(with_note("pass".to_string(), note)),
        };
        decision(files::respond(file, &md, cond, &extra, None), "pass")
    }
}

/// The URL file name of `rel` (for a proxy path with a query, the part
/// before `{q}`), for `Content-Type`.
fn base_name(rel: &RelPath) -> &str {
    let s = rel.as_str();
    let s = s.split(imagenext_core::layout::QUERY_MARK).next().unwrap_or(s);
    s.rsplit('/').next().unwrap_or(s)
}

fn with_note(s: String, note: OriginNote) -> String {
    match note.text() {
        Some(n) => format!("{s}; {n}"),
        None => s,
    }
}

/// Marks the response with the decision (for the debug log) before the
/// internal header is removed.
fn decision(mut r: Response<RespBody>, d: &str) -> Response<RespBody> {
    if let Ok(v) = http::HeaderValue::from_str(d) {
        r.headers_mut().insert("x-imagenext-decision", v);
    }
    r
}

fn strip_internal(mut r: Response<RespBody>, debug_header: bool) -> Response<RespBody> {
    r.headers_mut().remove("x-imagenext-decision");
    if !debug_header {
        r.headers_mut().remove("x-imagenext");
    }
    r
}

fn open(path: &Path) -> Option<(std::fs::File, std::fs::Metadata)> {
    // Before opening: opening a FIFO waits for a writer, and would hold this thread for ever.
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let f = std::fs::File::open(path).ok()?;
    let md = f.metadata().ok()?;
    md.is_file().then_some((f, md))
}

/// Opens a variant and checks it (`fstat`) against the original's time.
fn open_current(path: &Path, original: &FileStat) -> Option<(std::fs::File, std::fs::Metadata)> {
    let (f, md) = open(path)?;
    variant_is_current(&FileStat::from_metadata(&md), original).then_some((f, md))
}

/// Opens the worker; a cache built with other conversion settings is reset
/// first (as imagenext-watch and the modules' converter do), so that variants
/// made with the old settings are not served for ever.
fn open_worker(cfg: &Config, log: &Logger) -> Result<Worker, Error> {
    let w = Worker::open_rebuilding(cfg.clone(), log.clone())?;
    if w.stale_reason().is_none() {
        return Ok(w);
    }
    drop(w);
    match imagenext_worker::reset(cfg, log) {
        Ok(n) => log.emit(
            Event::info(events::CONFIG_STALE)
                .field("removed", n)
                .text(format!("reset the cache built with other settings ({n} files removed)")),
        ),
        Err(e @ Error::Locked { .. }) => log.emit(
            Event::warn(events::CONFIG_STALE)
                .err(&e)
                .text("cannot reset now (a batch holds the lock); run `imagenext-batch reset`"),
        ),
        Err(e) => return Err(e),
    }
    Worker::open_with_log(cfg.clone(), log.clone())
}

/// For tests: a clock-free "now".
pub fn now() -> SystemTime {
    SystemTime::now()
}
