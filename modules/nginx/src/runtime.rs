//! Start-up in the master (directories, `effective.toml`, the state check) and the state each
//! worker keeps per server (decider, records, disk guard, logger).

use std::cell::UnsafeCell;
use std::ffi::{CStr, CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::time::{Duration, Instant, SystemTime};

use imagenext_core::disk::DiskGuard;
use imagenext_core::log::{events, Event, LogFormat, LogLevel, Sink};
use imagenext_core::{effective, perms, prepare, settings, Config, Decider, Fs, Logger, MetaStore, Platform};
use ngx::ffi::*;
use ngx::ngx_log_error;

use crate::conf::{MainConf, Server};
use crate::logic::{error_log_line, probe_slots, start_when_busy, Probe, Recent};
use crate::module::module;
use crate::spawn;

/// The bundled converter. Each module has its own (the Apache module's is under `apache/`), so both
/// packages can be installed on one machine.
#[cfg(target_os = "freebsd")]
pub const CONVERTER: &str = "/usr/local/libexec/imagenext/nginx/imagenext-convert";
#[cfg(not(target_os = "freebsd"))]
pub const CONVERTER: &str = "/usr/libexec/imagenext/nginx/imagenext-convert";

/// Where module events go: the cycle's error log.
static LOG: AtomicPtr<ngx_log_t> = AtomicPtr::new(ptr::null_mut());

/// The error log's descriptor, for the converter's stderr.
pub fn error_log_fd() -> libc::c_int {
    let log = LOG.load(Ordering::Relaxed);
    unsafe {
        if log.is_null() || (*log).file.is_null() {
            return -1;
        }
        (*(*log).file).fd
    }
}

fn ngx_level(level: LogLevel) -> u32 {
    match level {
        LogLevel::Error => NGX_LOG_ERR,
        LogLevel::Warn => NGX_LOG_WARN,
        LogLevel::Info => NGX_LOG_INFO,
        LogLevel::Debug => NGX_LOG_DEBUG,
    }
}

/// The error log as the logger's sink: levels mapped to nginx's, nginx adds its own time stamp.
fn error_log_sink(format: LogFormat) -> Sink {
    Sink::Callback(Box::new(move |level, line| {
        let log = LOG.load(Ordering::Relaxed);
        if log.is_null() {
            return;
        }
        // Text lines start with a time stamp and the level; nginx writes both already.
        let line = error_log_line(format, line);
        ngx_log_error!(ngx_level(level), log, "imagenext: {}", line);
    }))
}

fn logger(config: &Config) -> Logger {
    Logger::from_config("nginx", config, error_log_sink(config.log.format))
}

/// The `http` block's main configuration of a cycle, if it has one.
pub unsafe fn main_conf(cycle: *mut ngx_cycle_t) -> Option<&'static mut MainConf> {
    let ctx = *(*cycle).conf_ctx.add(ngx_http_module.index) as *mut ngx_http_conf_ctx_t;
    if ctx.is_null() {
        return None;
    }
    let mcf = *(*ctx).main_conf.add(module().ctx_index) as *mut MainConf;
    (!mcf.is_null()).then(|| &mut *mcf)
}

unsafe fn servers(cycle: *mut ngx_cycle_t) -> Vec<&'static mut Server> {
    match main_conf(cycle) {
        Some(m) => m.servers.iter().filter_map(|&s| (*s).server.as_deref_mut()).collect(),
        None => Vec::new(),
    }
}

/// The user the workers run as (`user` directive), when the master is root.
unsafe fn worker_user(cycle: *mut ngx_cycle_t) -> Option<String> {
    if libc::geteuid() != 0 {
        return None;
    }
    let ccf = *(*cycle).conf_ctx.add(ngx_core_module.index) as *mut ngx_core_conf_t;
    if ccf.is_null() || (*ccf).username.is_null() {
        return None;
    }
    Some(CStr::from_ptr((*ccf).username).to_string_lossy().into_owned())
}

/// Master, after reading the configuration (start and every reload; not for `nginx -t`):
/// creates each site's directories as root and hands them to the workers' user, writes
/// `<state_dir>/effective.toml`, and checks the state directory.
pub unsafe extern "C" fn init_module(cycle: *mut ngx_cycle_t) -> ngx_int_t {
    if ngx_test_config != 0 {
        return NGX_OK as ngx_int_t;
    }
    LOG.store((*cycle).log, Ordering::Relaxed);
    let platform = Platform::current();
    let user = worker_user(cycle);
    for server in servers(cycle) {
        let cfg = &server.config;
        let log = logger(cfg);
        if let Err(e) = prepare::prepare_site(cfg, &platform, user.as_deref(), false) {
            log.emit(Event::error(events::FS_ERROR).err(&e).text(format!(
                "cannot prepare {} for the nginx user{}: {e}",
                cfg.state_dir.display(),
                user.as_deref().map(|u| format!(" ({u})")).unwrap_or_default()
            )));
        }
        server.stale = false;
        server.disabled = false;
        match settings::check(cfg) {
            Ok(state) => server.stale = state.stale_reason().is_some(),
            Err(e) => {
                // state.mismatch, cache.layout: serve originals, start nothing, and leave the
                // state directory (and its effective.toml) as the other package wrote it.
                let ev = e.event().unwrap_or(events::FS_ERROR);
                log.emit(Event::error(ev).err(&e).text(format!(
                    "{e}; the server at {}:{} serves originals only until this is fixed",
                    server.file, server.line
                )));
                server.disabled = true;
                continue;
            }
        }
        match effective::write(cfg) {
            Ok(_) => {
                if let Some(u) = user.as_deref().and_then(|u| perms::lookup_user(u).ok()) {
                    let p = effective::path(&cfg.state_dir);
                    let c = CString::new(p.as_os_str().as_bytes()).unwrap_or_default();
                    let _ = libc::chown(c.as_ptr(), u.uid, u.gid);
                }
            }
            Err(e) => log.emit(Event::error(events::FS_ERROR).err(&e)),
        }
    }
    NGX_OK as ngx_int_t
}

// ---------------------------------------------------------------------------
// Workers

/// One server's state in a worker.
pub struct Runtime {
    pub config: &'static Config,
    pub log: Logger,
    disk: DiskGuard,
    /// Borrows `meta` (declared first, so it is dropped first); replaced only through
    /// [`Runtime::reopen_meta`].
    decider: Decider<'static, MetaStore, Fs>,
    meta: Option<Box<MetaStore>>,
    /// `(dev, inode)` of `records/data.mdb` when it was opened: a reset (`imagenext-batch reset`, or
    /// the converter's after `config.stale`) replaces it, and the open one would be read forever.
    meta_id: Option<(u64, u64)>,
    next_meta_check: Instant,
    next_meta_try: Instant,
    next_flush: Instant,
    recent: Recent,
    effective: CString,
    /// The cache was built with other conversion settings and not yet reset.
    stale: bool,
    next_stale_check: Instant,
}

static FS: Fs = Fs;

/// How often a worker without records tries to open them (the converter creates them).
const META_RETRY: Duration = Duration::from_secs(60);

impl Runtime {
    fn new(config: &'static Config, stale: bool) -> Runtime {
        let log = logger(config);
        let meta = open_meta(config, &log).map(Box::new);
        let decider = Decider::new(config, meta.as_deref().map(|m| unsafe { &*(m as *const MetaStore) }), &FS);
        Runtime {
            config,
            disk: DiskGuard::new(config),
            decider,
            meta_id: meta.as_ref().and_then(|_| records_id(config)),
            meta,
            next_meta_check: Instant::now() + Duration::from_secs(1),
            next_meta_try: Instant::now() + META_RETRY,
            next_flush: Instant::now() + Duration::from_secs(60),
            recent: Recent::default(),
            effective: CString::new(effective::path(&config.state_dir).as_os_str().as_bytes()).unwrap_or_default(),
            log,
            stale,
            next_stale_check: Instant::now(),
        }
    }

    /// While the cache was built with other conversion settings, every handled request starts
    /// the converter (which resets the cache, `config.stale`, then converts); what exists is still
    /// served meanwhile. Rechecks `<state_dir>/settings` (a small file) at most once a second and
    /// reopens the records once the cache was reset.
    pub fn stale(&mut self) -> bool {
        if !self.stale {
            return false;
        }
        let now = Instant::now();
        if now >= self.next_stale_check {
            self.next_stale_check = now + Duration::from_secs(1);
            match settings::check(self.config) {
                Ok(state) if state.stale_reason().is_none() => {
                    self.stale = false;
                    // The reset deleted the records the workers had open.
                    self.reopen_meta();
                    self.next_meta_try = now + META_RETRY;
                }
                _ => {}
            }
        }
        self.stale
    }

    /// Closes the records (LMDB allows one environment per path and process) and opens them
    /// again; the decider is rebuilt around them.
    fn reopen_meta(&mut self) {
        self.decider = Decider::new(self.config, None, &FS);
        self.meta = None;
        self.meta = open_meta(self.config, &self.log).map(Box::new);
        self.meta_id = self.meta.as_ref().and_then(|_| records_id(self.config));
        // SAFETY: the box is owned by `self` and outlives `decider`, which is rebuilt (here)
        // before the box is ever replaced or dropped.
        let m = self.meta.as_deref().map(|m| unsafe { &*(m as *const MetaStore) });
        self.decider = Decider::new(self.config, m, &FS);
    }

    /// The decider, opening the records once they exist.
    pub fn decider(&mut self) -> &Decider<'static, MetaStore, Fs> {
        if self.meta.is_some() {
            let now = Instant::now();
            if now >= self.next_meta_check {
                self.next_meta_check = now + Duration::from_secs(1);
                if records_id(self.config) != self.meta_id {
                    self.reopen_meta();
                    self.next_meta_try = now + META_RETRY;
                }
            }
        }
        if self.meta.is_none() && self.config.uses_records() {
            let now = Instant::now();
            if now >= self.next_meta_try {
                self.next_meta_try = now + META_RETRY;
                self.reopen_meta();
            }
        }
        &self.decider
    }

    /// `min_free`, checked once every 100 image requests.
    pub fn disk_ok(&self) -> bool {
        self.disk.tick(&self.log)
    }

    /// After a response: start the converter for `file` unless it is running for it, every slot
    /// is busy (unless a deploy only rewrote it: [`start_when_busy`]), or it was started for it a
    /// moment ago.
    pub fn start_conversion(&mut self, file: &[u8], rel: &[u8]) {
        let now = Instant::now();
        if now >= self.next_flush {
            self.next_flush = now + Duration::from_secs(60);
            self.log.flush(false);
            self.recent.prune(now);
        }
        // Keyed by the original's identity: a replaced original is never held back.
        let identity = std::fs::metadata(OsStr::from_bytes(file)).ok().map(|md| {
            use std::os::unix::fs::MetadataExt;
            (md.mtime(), md.mtime_nsec(), md.size())
        });
        let key = Recent::key(rel, identity);
        if self.recent.held_back(&key, now) {
            return;
        }
        let rel_s = String::from_utf8_lossy(rel);
        match probe_slots(&self.config.state_dir, self.config.jobs, &rel_s, SystemTime::now()) {
            Probe::Free => {}
            Probe::AlreadyConverting => return,
            Probe::Busy => {
                let file_path = Path::new(OsStr::from_bytes(file));
                if !start_when_busy(self.config, &rel_s, file_path, SystemTime::now()) {
                    self.log.emit(Event::debug(events::CONVERT_BUSY).path(&rel_s));
                    return;
                }
            }
        }
        // The file is written at start-up and reload; a reset or a deleted state directory
        // removes it, so check (one stat) and write it again.
        if !Path::new(OsStr::from_bytes(self.effective.as_bytes())).exists() {
            if let Err(e) = effective::write(self.config) {
                self.log.emit(Event::error(events::FS_ERROR).err(&e));
            }
        }
        let converter = CString::new(CONVERTER).unwrap_or_default();
        let file_c = crate::module::cstring(file);
        let args = [
            converter.as_c_str(),
            c"--config",
            self.effective.as_c_str(),
            c"--",
            file_c.as_c_str(),
        ];
        match spawn::spawn_detached(&converter, &args, error_log_fd()) {
            Ok(()) => {
                self.recent.started(key, now);
            }
            Err(e) => self.log.emit(
                Event::error(events::CONVERT_SPAWN_FAILED)
                    .path(&rel_s)
                    .err(format!("{CONVERTER}: {e}")),
            ),
        }
    }
}

/// Identity of the records' data file (one `stat`).
fn records_id(config: &Config) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let md = std::fs::metadata(imagenext_core::meta::records_dir(&config.state_dir).join("data.mdb")).ok()?;
    Some((md.dev(), md.ino()))
}

fn open_meta(config: &Config, log: &Logger) -> Option<MetaStore> {
    if !config.uses_records() {
        return None;
    }
    match MetaStore::open_ro(config) {
        Ok(Some(m)) => Some(m),
        Ok(None) => None,
        Err(e) => {
            log.error(events::STORE_ERROR, &e);
            None
        }
    }
}

/// Per-worker runtimes, indexed by `Server::id`. Workers are single-threaded.
struct Runtimes(UnsafeCell<Vec<Option<Runtime>>>);
unsafe impl Sync for Runtimes {}
static RUNTIMES: Runtimes = Runtimes(UnsafeCell::new(Vec::new()));

pub fn get(id: usize) -> Option<&'static Runtime> {
    unsafe { (&*RUNTIMES.0.get()).get(id).and_then(|r| r.as_ref()) }
}

pub fn get_mut(id: usize) -> Option<&'static mut Runtime> {
    unsafe { (&mut *RUNTIMES.0.get()).get_mut(id).and_then(|r| r.as_mut()) }
}

/// Worker start: open the records (after the fork, as LMDB requires) and build the deciders.
pub unsafe extern "C" fn init_process(cycle: *mut ngx_cycle_t) -> ngx_int_t {
    LOG.store((*cycle).log, Ordering::Relaxed);
    let v = &mut *RUNTIMES.0.get();
    v.clear();
    for server in servers(cycle) {
        while v.len() <= server.id {
            v.push(None);
        }
        if server.disabled {
            continue;
        }
        // The configuration lives in the cycle's pool for the whole life of the worker.
        let config: &'static Config = &*(ptr::addr_of!(server.config));
        v[server.id] = Some(Runtime::new(config, server.stale));
    }
    NGX_OK as ngx_int_t
}

pub unsafe extern "C" fn exit_process(_cycle: *mut ngx_cycle_t) {
    let v = &mut *RUNTIMES.0.get();
    for rt in v.iter().flatten() {
        rt.log.flush(true);
    }
}
