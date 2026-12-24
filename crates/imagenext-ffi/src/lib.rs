//! C ABI over imagenext-core for the Apache module (`include/imagenext.h`).
//!
//! The module owns the web server interface (directives, inheritance, hooks, sending
//! files, starting the converter); this crate owns everything else:
//!
//! * the directive table, derived from [`config::KEYS`] (`ImageNext` + CamelCase);
//! * a **site**: the settings of one virtual host, validated by the core (errors are
//!   what `apachectl configtest` prints), plus per-process state (records opened
//!   lazily after `fork`, the `min_free` guard, the logger writing to the error log);
//! * the master's work: create the site's directories as root, hand them to the
//!   Apache user, write `<state_dir>/effective.toml`;
//! * the decision for one request, and the `fstat` check of the opened variant.
//!
//! No threads are started, no conversion happens here, and no lock is taken.
//! Every function catches panics; a panic means "pass" (Apache serves the original).

#![allow(non_camel_case_types)]
#![allow(clippy::missing_safety_doc)]

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use imagenext_core::config::{self, Kind, Owner, KEYS};
use imagenext_core::decide::variant_is_current;
use imagenext_core::disk::DiskGuard;
use imagenext_core::log::{events, Event, LogLevel, Logger, Sink};
use imagenext_core::settings::StaleWatch;
use imagenext_core::{
    effective, lock, prepare, settings, slots, Action, Config, Decider, Error, FileStat, Form, Fs, Input, MetaStore,
    Platform, RelPath, Scope,
};

// ---------------------------------------------------------------------------
// Strings

fn cstring(s: impl Into<Vec<u8>>) -> CString {
    CString::new(s).unwrap_or_else(|e| {
        let mut v = e.into_vec();
        v.retain(|&b| b != 0);
        CString::new(v).expect("no NUL left")
    })
}

unsafe fn str_arg<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() {
        None
    } else {
        CStr::from_ptr(p).to_str().ok()
    }
}

fn set_err(err: *mut *mut c_char, msg: &str) {
    if !err.is_null() {
        unsafe { *err = cstring(msg).into_raw() };
    }
}

/// Frees a string returned by this library (`err` outputs, [`inx_check_value`]).
#[no_mangle]
pub unsafe extern "C" fn inx_string_free(s: *mut c_char) {
    if !s.is_null() {
        drop(CString::from_raw(s));
    }
}

fn guard<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

// ---------------------------------------------------------------------------
// Directives

/// One `ImageNext…` directive (every setting every form reads).
#[repr(C)]
pub struct inx_directive {
    /// `ImageNextWebpQuality`
    pub name: *const c_char,
    /// `webp.quality`: the key to pass back with the value.
    pub key: *const c_char,
    /// Lists (`ImageNextExclude a/** b/**`) take several words.
    pub list: c_int,
    /// Paths and permissions: only in the server configuration and virtual hosts.
    pub server_only: c_int,
    /// A one-line description for `httpd -L` and error messages.
    pub help: *const c_char,
}

struct Directives {
    _strings: Vec<CString>,
    table: Vec<inx_directive>,
}
// SAFETY: the pointers point into `_strings`, which is never changed.
unsafe impl Send for Directives {}
unsafe impl Sync for Directives {}

fn directives() -> &'static Directives {
    static D: OnceLock<Directives> = OnceLock::new();
    D.get_or_init(|| {
        let mut strings = Vec::new();
        let mut table = Vec::new();
        for (key, kind, owner) in KEYS {
            if *owner != Owner::Every {
                continue;
            }
            let name = cstring(config::directive_name(key));
            let k = cstring(*key);
            let what = match kind {
                Kind::Path => "a path",
                Kind::Bool => "On or Off",
                Kind::Int => "a whole number",
                Kind::Float => "a number",
                Kind::List => "words separated by spaces",
                Kind::Duration => "a duration such as 5s or 1d",
                Kind::Size => "a size such as 1GB",
                Kind::Mode => "an octal mode such as 0644",
                Kind::Text => "a value",
            };
            let help = cstring(format!("image/next setting `{key}`: {what}"));
            table.push(inx_directive {
                name: name.as_ptr(),
                key: k.as_ptr(),
                list: (*kind == Kind::List) as c_int,
                server_only: config::server_config_only(key) as c_int,
                help: help.as_ptr(),
            });
            strings.extend([name, k, help]);
        }
        Directives {
            _strings: strings,
            table,
        }
    })
}

/// Number of setting directives (without `ImageNext On|Off`).
#[no_mangle]
pub extern "C" fn inx_directive_count() -> usize {
    guard(0, || directives().table.len())
}

/// The directive `i` (`0 <= i < inx_directive_count()`), valid for the life of the process.
#[no_mangle]
pub extern "C" fn inx_directive_at(i: usize) -> *const inx_directive {
    guard(std::ptr::null(), || {
        directives()
            .table
            .get(i)
            .map_or(std::ptr::null(), |d| d as *const inx_directive)
    })
}

/// The directive whose `key` (`webp.quality`) is `key`, or `NULL`.
#[no_mangle]
pub unsafe extern "C" fn inx_directive_find(key: *const c_char) -> *const inx_directive {
    if key.is_null() {
        return std::ptr::null();
    }
    let k = CStr::from_ptr(key);
    guard(std::ptr::null(), || {
        directives()
            .table
            .iter()
            .find(|d| CStr::from_ptr(d.key) == k)
            .map_or(std::ptr::null(), |d| d as *const inx_directive)
    })
}

/// Checks one value alone (type, choice): `NULL` when fine, otherwise the message
/// (free it with [`inx_string_free`]). Whole-site checks (ranges, paths) come with
/// [`inx_site_new`].
#[no_mangle]
pub unsafe extern "C" fn inx_check_value(key: *const c_char, value: *const c_char) -> *mut c_char {
    guard(std::ptr::null_mut(), || {
        let (Some(k), Some(v)) = (str_arg(key), str_arg(value)) else {
            return cstring("not UTF-8").into_raw();
        };
        let mut i = Input::default();
        match i.set(k, v) {
            Ok(()) => std::ptr::null_mut(),
            Err(e) => cstring(message(&e)).into_raw(),
        }
    })
}

fn message(e: &Error) -> String {
    match e {
        Error::Config(m) => m.clone(),
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Sites

/// Receives each log line with its level (0 error, 1 warn, 2 info, 3 debug).
pub type inx_log_fn = Option<unsafe extern "C" fn(ctx: *mut c_void, level: c_int, line: *const c_char)>;

#[derive(Clone, Copy)]
struct LogTarget {
    f: inx_log_fn,
    ctx: *mut c_void,
}
// SAFETY: the module's callback (ap_log_error) is thread-safe; ctx is a server_rec
// that lives as long as the configuration.
unsafe impl Send for LogTarget {}
unsafe impl Sync for LogTarget {}

fn level_number(l: LogLevel) -> c_int {
    match l {
        LogLevel::Error => 0,
        LogLevel::Warn => 1,
        LogLevel::Info => 2,
        LogLevel::Debug => 3,
    }
}

fn logger_for(cfg: &Config, target: LogTarget) -> Logger {
    let sink = match target.f {
        Some(_) => Sink::Callback(Box::new(move |level, line| {
            let t = target;
            if let Some(f) = t.f {
                let c = cstring(line);
                unsafe { f(t.ctx, level_number(level), c.as_ptr()) };
            }
        })),
        None => Sink::Stderr,
    };
    Logger::from_config("apache", cfg, sink)
}

/// The records of this process, opened lazily (LMDB must be opened after `fork`).
#[derive(Default)]
struct Records {
    pid: u32,
    store: Option<MetaStore>,
    /// The `data.mdb` the store was opened on: a reset (the converter after
    /// `config.stale`, `imagenext-batch reset`) replaces it, and this process
    /// would otherwise keep reading the deleted one.
    file: Option<(u64, u64)>,
    next_try: Option<Instant>,
}

fn data_file_id(cfg: &Config) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let md = std::fs::metadata(imagenext_core::meta::records_dir(&cfg.state_dir).join("data.mdb")).ok()?;
    Some((md.dev(), md.ino()))
}

/// One virtual host's settings and this process's state for it.
pub struct inx_site {
    cfg: Config,
    scope: Scope,
    log: Logger,
    target: LogTarget,
    disk: DiskGuard,
    /// Shared with the sites derived from this one (same state directory: heed
    /// opens a path once per process).
    records: Arc<Mutex<Records>>,
    /// Set by the master when the state directory cannot be used
    /// (`state.mismatch`, `cache.layout`): serve originals, convert nothing.
    unusable: Mutex<Option<String>>,
    /// Whether the cache was built with other conversion settings (`config.stale`), read
    /// at most once a second. Only for a virtual host's own site: a `.htaccess` that
    /// changes conversion settings would look stale against the virtual host's cache.
    stale: Option<StaleWatch>,
    /// What it was built from, to derive `.htaccess` variants.
    paths: Vec<(String, String)>,
    docroot: String,
    base: PathBuf,
    derived: Mutex<HashMap<String, Result<Box<inx_site>, CString>>>,
    c_extensions: CString,
    c_effective: CString,
    c_name: CString,
    c_root: CString,
    c_cache: CString,
    c_state: CString,
}

unsafe fn pairs_from(kv: *const *const c_char, n: usize) -> Result<Vec<(String, String)>, String> {
    if n > 0 && kv.is_null() {
        return Err("settings: NULL array".into());
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let k = str_arg(*kv.add(2 * i)).ok_or("a setting name is NULL or not UTF-8")?;
        let v = str_arg(*kv.add(2 * i + 1)).ok_or_else(|| format!("{k}: the value is not UTF-8"))?;
        out.push((k.to_string(), v.to_string()));
    }
    Ok(out)
}

fn build(
    paths: Vec<(String, String)>,
    pairs: &[(String, String)],
    docroot: &str,
    base: &Path,
    target: LogTarget,
    records: Option<Arc<Mutex<Records>>>,
) -> Result<inx_site, String> {
    let mut input = Input::default();
    for (k, v) in paths.iter().chain(pairs) {
        input
            .set(k, v)
            .map_err(|e| format!("{}: {}", config::directive_name(k), message(&e)))?;
    }
    if input.root.is_none() && !docroot.is_empty() {
        input.root = Some(PathBuf::from(docroot.trim_end_matches('/')).to_path_buf());
        if docroot == "/" {
            input.root = Some(PathBuf::from("/"));
        }
    }
    let cfg = Config::from_input(Form::ApacheModule, input, base, &Platform::current()).map_err(|e| message(&e))?;
    let log = logger_for(&cfg, target);
    let exts = cfg
        .extensions
        .iter()
        .map(|e| e.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    Ok(inx_site {
        stale: records.is_none().then(StaleWatch::default),
        scope: Scope::new(&cfg),
        disk: DiskGuard::new(&cfg),
        records: records.unwrap_or_default(),
        unusable: Mutex::new(None),
        c_extensions: cstring(exts),
        c_effective: cstring(effective::path(&cfg.state_dir).display().to_string()),
        c_name: cstring(cfg.site.clone()),
        c_root: cstring(cfg.root.display().to_string()),
        c_cache: cstring(cfg.cache_dir.display().to_string()),
        c_state: cstring(cfg.state_dir.display().to_string()),
        cfg,
        log,
        target,
        paths,
        docroot: docroot.to_string(),
        base: base.to_path_buf(),
        derived: Mutex::new(HashMap::new()),
    })
}

/// Builds a virtual host's site.
///
/// * `paths` / `npaths`: the server-only settings of the virtual host (`root`,
///   `cache_dir`, `state_dir`, `group`, `file_mode`, `dir_mode`, `log.file`) as
///   key, value, key, value…;
/// * `pairs` / `npairs`: every other setting, in the order Apache merged them
///   (later ones win);
/// * `document_root`: the default `root`; `base`: resolves relative paths (`ServerRoot`);
/// * `log` / `log_ctx`: where log lines go (`NULL` `log`: stderr).
///
/// Returns `NULL` and sets `*err` (free with [`inx_string_free`]) when the settings
/// are invalid: that message is what `configtest` shows.
#[no_mangle]
pub unsafe extern "C" fn inx_site_new(
    paths: *const *const c_char,
    npaths: usize,
    pairs: *const *const c_char,
    npairs: usize,
    document_root: *const c_char,
    base: *const c_char,
    log: inx_log_fn,
    log_ctx: *mut c_void,
    err: *mut *mut c_char,
) -> *mut inx_site {
    let r = guard(Err("internal error (panic)".to_string()), || {
        let paths = pairs_from(paths, npaths)?;
        let pairs = pairs_from(pairs, npairs)?;
        let docroot = str_arg(document_root).unwrap_or("");
        let base = str_arg(base).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
        build(paths, &pairs, docroot, &base, LogTarget { f: log, ctx: log_ctx }, None)
    });
    match r {
        Ok(s) => Box::into_raw(Box::new(s)),
        Err(m) => {
            set_err(err, &m);
            std::ptr::null_mut()
        }
    }
}

/// Frees a site (and its derived `.htaccess` sites).
#[no_mangle]
pub unsafe extern "C" fn inx_site_free(site: *mut inx_site) {
    if !site.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(Box::from_raw(site))));
    }
}

/// The site with the settings of an `.htaccess` (or `<Directory>` at the document
/// root) applied: `pairs` are all the non-path settings for the request, merged.
/// Built once per process and per distinct set of settings, owned by `base`.
/// `NULL` with `*err` when they are invalid (the module answers 500).
#[no_mangle]
pub unsafe extern "C" fn inx_site_derive(
    base: *const inx_site,
    pairs: *const *const c_char,
    npairs: usize,
    err: *mut *mut c_char,
) -> *const inx_site {
    let Some(b) = base.as_ref() else {
        return std::ptr::null();
    };
    let r = guard(Err("internal error (panic)".to_string()), || {
        let pairs = pairs_from(pairs, npairs)?;
        let key = pairs
            .iter()
            .map(|(k, v)| format!("{k}\u{1}{v}"))
            .collect::<Vec<_>>()
            .join("\u{2}");
        let mut d = b.derived.lock().unwrap_or_else(|e| e.into_inner());
        let entry = d.entry(key).or_insert_with(|| {
            match build(
                b.paths.clone(),
                &pairs,
                &b.docroot,
                &b.base,
                b.target,
                Some(b.records.clone()),
            ) {
                Ok(s) => {
                    // An unusable state directory stays unusable.
                    *s.unusable.lock().unwrap() = b.unusable.lock().unwrap().clone();
                    Ok(Box::new(s))
                }
                Err(m) => {
                    b.log
                        .emit(Event::error("config.invalid").text(format!(".htaccess: {m}")));
                    Err(cstring(m))
                }
            }
        });
        match entry {
            Ok(s) => Ok(&**s as *const inx_site),
            Err(m) => Err(m.to_string_lossy().into_owned()),
        }
    });
    match r {
        Ok(p) => p,
        Err(m) => {
            set_err(err, &m);
            std::ptr::null()
        }
    }
}

macro_rules! getter {
    ($name:ident, $field:ident) => {
        #[no_mangle]
        pub unsafe extern "C" fn $name(site: *const inx_site) -> *const c_char {
            site.as_ref().map_or(std::ptr::null(), |s| s.$field.as_ptr())
        }
    };
}
getter!(inx_site_extensions, c_extensions);
getter!(inx_site_effective_path, c_effective);
getter!(inx_site_name, c_name);
getter!(inx_site_root, c_root);
getter!(inx_site_cache_dir, c_cache);
getter!(inx_site_state_dir, c_state);

/// The master's start-up work for a site, as root: create the site's directories,
/// hand them to `user` (the Apache user; `NULL` or not root: hand over nothing),
/// write `<state_dir>/effective.toml`, and check the state directory
/// (`state.mismatch`, `cache.layout` make the site serve originals only, logged).
/// Returns 0, or -1 with `*err` (logged by the caller; the site then serves originals).
#[no_mangle]
pub unsafe extern "C" fn inx_site_prepare(site: *const inx_site, user: *const c_char, err: *mut *mut c_char) -> c_int {
    let Some(s) = site.as_ref() else { return -1 };
    let user = str_arg(user).filter(|_| imagenext_core::perms::is_root());
    let r = guard(Err("internal error (panic)".to_string()), || {
        let platform = Platform::current();
        prepare::prepare_site(&s.cfg, &platform, user, false).map_err(|e| message(&e))?;
        effective::write(&s.cfg).map_err(|e| message(&e))?;
        // Hand the file we just wrote (as root) over as well.
        prepare::prepare_site(&s.cfg, &platform, user, false).map_err(|e| message(&e))?;
        Ok(())
    });
    let r = r.and_then(|()| {
        guard(Ok(()), || match settings::check(&s.cfg) {
            Ok(_) => Ok(()),
            Err(e @ (Error::StateMismatch { .. } | Error::CacheLayout { .. })) => {
                let ev = e.event().unwrap_or(events::STATE_MISMATCH);
                let hint = match &e {
                    Error::StateMismatch { .. } => {
                        " (align ImageNextCacheDir with the other package, or set another ImageNextStateDir)"
                    }
                    _ => " (run `sudo -u <web server user> imagenext-batch reset --config <effective.toml>` to start a new cache)",
                };
                s.log
                    .emit(Event::error(ev).err(&e).text(format!("{e}{hint}; serving originals")));
                *s.unusable.lock().unwrap() = Some(e.to_string());
                Ok(())
            }
            Err(_) => Ok(()),
        })
    });
    match r {
        Ok(()) => 0,
        Err(m) => {
            set_err(err, &m);
            -1
        }
    }
}

/// 1 when the cache was built with other conversion settings (`config.stale`):
/// the master then runs the converter with `--reset-if-stale` as the Apache user.
/// A changed quality alone leaves every variant current to the decision, so no
/// request would start a converter that notices.
#[no_mangle]
pub unsafe extern "C" fn inx_site_stale(site: *const inx_site) -> c_int {
    let Some(s) = site.as_ref() else { return 0 };
    guard(0, || {
        matches!(settings::check(&s.cfg), Ok(settings::SettingsState::Stale { .. })) as c_int
    })
}

/// Before starting the converter: rewrites `effective.toml` when the settings
/// differ from it (an `.htaccess` changed them, or it was removed). Returns 1 when
/// the converter may start, 0 when it must not (logged).
#[no_mangle]
pub unsafe extern "C" fn inx_site_before_spawn(site: *const inx_site) -> c_int {
    let Some(s) = site.as_ref() else { return 0 };
    guard(0, || match effective::write(&s.cfg) {
        Ok(_) => 1,
        Err(e) => {
            s.log.emit(Event::error(events::FS_ERROR).err(&e));
            // An older file still lets the converter work.
            effective::path(&s.cfg.state_dir).exists() as c_int
        }
    })
}

/// Logs `convert.spawn_failed` (the module could not start the converter).
#[no_mangle]
pub unsafe extern "C" fn inx_site_log_spawn_failed(site: *const inx_site, what: *const c_char) {
    if let Some(s) = site.as_ref() {
        let what = str_arg(what).unwrap_or("?").to_string();
        guard((), || {
            s.log.emit(Event::error(events::CONVERT_SPAWN_FAILED).err(&what));
        })
    }
}

/// Writes the counts of folded errors (call now and then, e.g. from a cleanup).
#[no_mangle]
pub unsafe extern "C" fn inx_site_flush_log(site: *const inx_site) {
    if let Some(s) = site.as_ref() {
        guard((), || s.log.flush(false))
    }
}

impl inx_site {
    fn records(&self) -> Option<MetaStore> {
        if !self.cfg.uses_records() {
            return None;
        }
        let mut r = self.records.lock().unwrap_or_else(|e| e.into_inner());
        let pid = std::process::id();
        if r.pid != pid {
            // A new process (after fork): never use the parent's environment.
            *r = Records {
                pid,
                ..Records::default()
            };
        }
        if r.store.is_none() && r.next_try.is_none_or(|t| Instant::now() >= t) {
            let file = data_file_id(&self.cfg);
            match MetaStore::open_ro(&self.cfg) {
                Ok(Some(m)) => {
                    r.store = Some(m);
                    r.file = file;
                }
                // Nothing converted yet.
                Ok(None) => r.next_try = Some(Instant::now() + Duration::from_secs(10)),
                Err(e) => {
                    self.log.emit(Event::error(events::STORE_ERROR).err(&e));
                    r.next_try = Some(Instant::now() + Duration::from_secs(60));
                }
            }
        }
        r.store.clone()
    }

    /// True (and the store dropped) when the records were replaced since this
    /// process opened them. Checked only when a decision would start a converter.
    fn records_replaced(&self) -> bool {
        let mut r = self.records.lock().unwrap_or_else(|e| e.into_inner());
        if r.store.is_none() || r.file == data_file_id(&self.cfg) {
            return false;
        }
        r.store = None;
        r.file = None;
        r.next_try = None;
        true
    }

    /// Why no converter should start for `rel` now (all slots taken, or this
    /// image is being converted). The converter would find the same; checking
    /// here saves a fork per request while a site converts. Busy slots do not
    /// stop an original that a deploy only rewrote
    /// ([`slots::worth_starting_when_busy`]).
    fn slots_taken(&self, rel: &RelPath) -> Option<&'static str> {
        let dir = slots::slots_dir(&self.cfg.state_dir);
        let now = SystemTime::now();
        let jobs = self.cfg.jobs.max(1);
        let mut held = 0;
        for n in 0..jobs {
            let p = dir.join(format!("{n}.lock"));
            if let Some(h) = lock::read_holder(&p) {
                if lock::stale_reason(&p, &h, now).is_none() {
                    if h.path.as_deref() == Some(rel.as_str()) {
                        return Some("converting");
                    }
                    held += 1;
                }
            }
        }
        if held < jobs {
            return None;
        }
        // A deploy that rewrote the original without changing it: the converter re-stamps it (and the
        // site) without a slot, so start it anyway.
        let rewritten = FileStat::of(&rel.source_path(&self.cfg.root))
            .is_some_and(|o| slots::worth_starting_when_busy(&self.cfg, rel, &o, now));
        (!rewritten).then_some("busy")
    }
}

// ---------------------------------------------------------------------------
// Decisions

pub const INX_PASS: c_int = 0;
pub const INX_VARIANT: c_int = 1;
pub const INX_ORIGINAL: c_int = 2;
pub const INX_NOT_FOUND: c_int = 3;
pub const INX_BAD_PATH: c_int = 4;

/// What to send. Strings are owned by the decision; `NULL` means "none".
#[repr(C)]
pub struct inx_decision {
    /// `INX_PASS`, `INX_VARIANT`, `INX_ORIGINAL`, `INX_NOT_FOUND`, `INX_BAD_PATH`
    pub action: c_int,
    /// Start the converter for the original after the response (`INX_ORIGINAL`,
    /// and `INX_VARIANT` while another wanted format is not known yet).
    pub convert: c_int,
    /// Send `Vary: Accept`.
    pub vary: c_int,
    /// `INX_VARIANT`: the file to open and send.
    pub variant_path: *const c_char,
    /// `INX_VARIANT`: `image/webp` or `image/avif`.
    pub content_type: *const c_char,
    /// `Cache-Control` value, or `NULL`.
    pub cache_control: *const c_char,
    /// `X-Imagenext` value when `debug_header` is on, or `NULL`.
    pub debug_header: *const c_char,
    /// For `%{IMAGENEXT}e`: `variant-webp`, `variant-avif`, `original`,
    /// `original-converting`, `pass`.
    pub note: *const c_char,
}

#[repr(C)]
struct Decision {
    c: inx_decision,
    original: Option<FileStat>,
    cache_short: Option<String>,
    debug: bool,
    strings: Vec<CString>,
}

impl Decision {
    fn new() -> Decision {
        Decision {
            c: inx_decision {
                action: INX_PASS,
                convert: 0,
                vary: 0,
                variant_path: std::ptr::null(),
                content_type: std::ptr::null(),
                cache_control: std::ptr::null(),
                debug_header: std::ptr::null(),
                note: std::ptr::null(),
            },
            original: None,
            cache_short: None,
            debug: false,
            strings: Vec::new(),
        }
    }

    fn keep(&mut self, s: impl Into<Vec<u8>>) -> *const c_char {
        let c = cstring(s);
        let p = c.as_ptr();
        self.strings.push(c);
        p
    }

    fn original(&mut self, convert: bool, vary: bool, cache: Option<String>, reason: &str) {
        self.c.action = INX_ORIGINAL;
        self.c.convert = convert as c_int;
        self.c.vary = vary as c_int;
        self.c.variant_path = std::ptr::null();
        self.c.content_type = std::ptr::null();
        self.c.cache_control = cache.map_or(std::ptr::null(), |c| self.keep(c));
        self.c.note = self.keep(if convert { "original-converting" } else { "original" });
        self.c.debug_header = if self.debug {
            let mut h = format!("original; reason={reason}");
            if convert {
                h.push_str("; converting");
            }
            self.keep(h)
        } else {
            std::ptr::null()
        };
    }
}

/// Decides for the file Apache mapped the request to (`r->filename`) with the
/// request's `Accept` (may be `NULL`). Never `NULL`; free with [`inx_decision_free`].
#[no_mangle]
pub unsafe extern "C" fn inx_decide(
    site: *const inx_site,
    filename: *const c_char,
    accept: *const c_char,
) -> *mut inx_decision {
    let mut d = Box::new(Decision::new());
    if let Some(s) = site.as_ref() {
        let file = str_arg(filename);
        let accept = str_arg(accept);
        let mut work = Decision::new();
        if guard(false, || {
            decide_into(s, file, accept, &mut work);
            true
        }) {
            *d = work;
        }
    }
    if d.c.note.is_null() {
        d.c.note = d.keep("pass");
    }
    Box::into_raw(d) as *mut inx_decision
}

fn decide_into(s: &inx_site, file: Option<&str>, accept: Option<&str>, d: &mut Decision) {
    d.debug = s.cfg.debug_header;
    let pass = |d: &mut Decision| {
        d.c.action = INX_PASS;
        d.c.note = d.keep("pass");
        if d.debug {
            d.c.debug_header = d.keep("pass");
        }
    };
    let Some(file) = file else { return pass(d) };
    if s.unusable.lock().map(|u| u.is_some()).unwrap_or(true) {
        return pass(d);
    }
    let rel = match RelPath::from_file(&s.cfg.root, Path::new(file)) {
        Ok(r) => r,
        Err(imagenext_core::PathError::OutsideRoot) => return pass(d),
        Err(e) => {
            s.log.emit(
                Event::debug(events::PATH_REJECTED)
                    .field("path", file.to_string())
                    .text(format!("{file}: {e:?}")),
            );
            d.c.action = INX_BAD_PATH;
            return;
        }
    };
    let mut meta = s.records();
    // Stale: existing variants are still sent, and the converter (which resets the cache
    // first) is started after the response, also when the master's reset on reload failed.
    let stale = s.stale.as_ref().is_some_and(|w| w.is_stale(&s.cfg));
    let (mut action, mut store_err) = Decider::with_scope(&s.cfg, meta.as_ref(), &Fs, &s.scope)
        .with_stale(stale)
        .decide_reporting(&rel, accept);
    if matches!(action, Action::Original { convert: true, .. }) && s.records_replaced() {
        // Close this thread's handle first: heed refuses a second open of a path.
        drop(meta.take());
        meta = s.records();
        (action, store_err) = Decider::with_scope(&s.cfg, meta.as_ref(), &Fs, &s.scope)
            .with_stale(stale)
            .decide_reporting(&rel, accept);
    }
    if let Some(e) = store_err {
        s.log.emit(Event::error(events::STORE_ERROR).err(&e));
        // Reopen later: the store may have been reset.
        if let Ok(mut r) = s.records.lock() {
            r.store = None;
            r.next_try = Some(Instant::now() + Duration::from_secs(60));
        }
    }
    let cache = action.cache_class().and_then(|c| s.cfg.cache_control(c));
    d.cache_short = s.cfg.cache_control(imagenext_core::CacheClass::Short);
    match action {
        Action::Pass => pass(d),
        Action::NotFound => d.c.action = INX_NOT_FOUND,
        Action::BadPath(e) => {
            s.log
                .emit(Event::debug(events::PATH_REJECTED).path(&rel).text(format!("{e:?}")));
            d.c.action = INX_BAD_PATH;
        }
        Action::Variant {
            path,
            format,
            original,
            convert,
        } => {
            // The disk guard counts every image request.
            let disk_ok = s.disk.tick(&s.log);
            // Another wanted format is not known yet (`policy smallest`): send this
            // one and start the converter after the response as well.
            let start = convert && disk_ok && s.slots_taken(&rel).is_none();
            d.c.action = INX_VARIANT;
            d.c.convert = start as c_int;
            d.c.vary = 1;
            d.c.variant_path = d.keep(path.display().to_string());
            d.c.content_type = d.keep(format.content_type());
            d.c.cache_control = cache.map_or(std::ptr::null(), |c| d.keep(c));
            d.c.note = d.keep(format!("variant-{}", format.extension()));
            if d.debug {
                let mut h = format!("variant={}", format.extension());
                if start {
                    h.push_str("; converting");
                }
                d.c.debug_header = d.keep(h);
            }
            d.original = Some(original);
            // Keep `rel` for a stale variant: the module starts the converter then.
        }
        Action::Original { convert, vary } => {
            let disk_ok = s.disk.tick(&s.log);
            let (convert, reason) = if !convert {
                (false, if vary { "not-accepted" } else { "rejected" })
            } else if !disk_ok {
                (false, "disk-low")
            } else {
                match s.slots_taken(&rel) {
                    Some(why) => {
                        s.log.emit(
                            Event::debug(events::CONVERT_BUSY)
                                .path(&rel)
                                .text(format!("{rel}: {why}")),
                        );
                        (false, why)
                    }
                    None => (true, "not-converted-yet"),
                }
            };
            d.original(convert, vary, cache, reason);
        }
    }
}

/// The response header `i` of a decision (`0, 1, …` until it returns 0): `Vary: Accept` (merged into
/// an existing `Vary`, `*merge` = 1), `Cache-Control`, `X-Imagenext`, in that order, as the decision
/// calls for. The module sets them as they come; after [`inx_decision_verify_fd`] they describe the
/// original. Strings live as long as the decision.
#[no_mangle]
pub unsafe extern "C" fn inx_decision_header(
    decision: *const inx_decision,
    i: usize,
    name: *mut *const c_char,
    value: *mut *const c_char,
    merge: *mut c_int,
) -> c_int {
    let Some(d) = decision.as_ref() else { return 0 };
    if name.is_null() || value.is_null() {
        return 0;
    }
    let mut list: [(&'static CStr, *const c_char, c_int); 3] = [(c"", std::ptr::null(), 0); 3];
    let mut n = 0;
    if d.vary != 0 {
        list[n] = (c"Vary", c"Accept".as_ptr(), 1);
        n += 1;
    }
    if !d.cache_control.is_null() {
        list[n] = (c"Cache-Control", d.cache_control, 0);
        n += 1;
    }
    if !d.debug_header.is_null() {
        list[n] = (c"X-Imagenext", d.debug_header, 0);
        n += 1;
    }
    if i >= n {
        return 0;
    }
    *name = list[i].0.as_ptr();
    *value = list[i].1;
    if !merge.is_null() {
        *merge = list[i].2;
    }
    1
}

/// Checks the variant the module opened (`fd`) against the original: 1 when it
/// is current. Otherwise turns the decision into "original, convert" (with the
/// short cache) and returns 0: send the original and start the converter.
#[no_mangle]
pub unsafe extern "C" fn inx_decision_verify_fd(decision: *mut inx_decision, fd: c_int) -> c_int {
    let Some(d) = (decision as *mut Decision).as_mut() else {
        return 0;
    };
    guard(0, || {
        let Some(original) = d.original else { return 0 };
        let current = fd >= 0 && {
            let mut st: libc::stat = std::mem::zeroed();
            libc::fstat(fd, &mut st) == 0 && {
                let opened = stat_to_filestat(&st);
                variant_is_current(&opened, &original)
            }
        };
        if current {
            1
        } else {
            let cache = d.cache_short.clone();
            d.original(true, true, cache, "stale-variant");
            0
        }
    })
}

#[allow(clippy::unnecessary_cast)] // the field types differ between systems
fn stat_to_filestat(st: &libc::stat) -> FileStat {
    let (sec, nsec) = (st.st_mtime as i64, st.st_mtime_nsec as u32);
    FileStat {
        size: st.st_size as u64,
        mtime: sec,
        mtime_nsec: nsec,
        inode: Some(st.st_ino as u64),
        device: Some(st.st_dev as u64),
    }
}

/// Frees a decision.
#[no_mangle]
pub unsafe extern "C" fn inx_decision_free(decision: *mut inx_decision) {
    if !decision.is_null() {
        drop(Box::from_raw(decision as *mut Decision));
    }
}

// ---------------------------------------------------------------------------
// Request filtering and small decisions the module would otherwise make in C

/// `ImageNext On|Off` as merged by Apache: -1 unset (inherit), 0 Off, 1 On. A directory or
/// `.htaccess` (`add`) overrides its parent (`base`).
#[no_mangle]
pub extern "C" fn inx_merge_enabled(base: c_int, add: c_int) -> c_int {
    if add != -1 {
        add
    } else {
        base
    }
}

/// The extensions a request is checked against before a site exists (`ImageNext On` without one).
const DEFAULT_EXTENSIONS: &str = "jpg jpeg png gif";

/// Whether the extension of `filename`'s last segment is one of the words of `list`
/// (case-insensitive). A dot in a directory name is not an extension.
fn extension_in(list: &str, filename: &[u8]) -> bool {
    let name = match filename.iter().rposition(|&b| b == b'/') {
        Some(i) => &filename[i + 1..],
        None => filename,
    };
    let Some(dot) = name.iter().rposition(|&b| b == b'.') else {
        return false;
    };
    let ext = &name[dot + 1..];
    !ext.is_empty()
        && list
            .split_ascii_whitespace()
            .any(|w| w.as_bytes().eq_ignore_ascii_case(ext))
}

/// 1 when `filename` (`r->filename`, any bytes) has one of the site's `extensions`; `site` NULL:
/// the default extensions.
#[no_mangle]
pub unsafe extern "C" fn inx_site_handles(site: *const inx_site, filename: *const c_char) -> c_int {
    if filename.is_null() {
        return 0;
    }
    let f = CStr::from_ptr(filename).to_bytes();
    guard(0, || match site.as_ref() {
        Some(s) => extension_in(s.c_extensions.to_str().unwrap_or(""), f) as c_int,
        None => extension_in(DEFAULT_EXTENSIONS, f) as c_int,
    })
}

/// What `fixups` knows about a request before deciding (fields of `request_rec`).
#[repr(C)]
pub struct inx_request {
    /// Merged `ImageNext`: 1 On.
    pub enabled: c_int,
    /// `r->main != NULL`.
    pub subrequest: c_int,
    /// `r->method_number == M_GET` (HEAD is a GET with `header_only`).
    pub method_get: c_int,
    /// `r->proxyreq`.
    pub proxyreq: c_int,
    /// `r->handler`, or NULL.
    pub handler: *const c_char,
    /// `r->finfo.filetype == APR_REG`.
    pub regular_file: c_int,
    /// `r->path_info`, or NULL.
    pub path_info: *const c_char,
    /// `r->filename`, or NULL.
    pub filename: *const c_char,
}

/// 1 when the module decides for this request: enabled, the main request, GET or HEAD, one of the
/// site's extensions (`site` NULL: the defaults), and served by Apache as a static file (no other
/// handler, no proxy, an existing regular file, no `PATH_INFO`). Everything else is declined after
/// these comparisons: no `stat`, no headers. Conditional (`If-*`) and `Range` requests are decided
/// too: Apache's standard filters answer them for the file that is sent.
#[no_mangle]
pub unsafe extern "C" fn inx_request_eligible(req: *const inx_request, site: *const inx_site) -> c_int {
    let Some(r) = req.as_ref() else { return 0 };
    if r.enabled != 1 || r.subrequest != 0 || r.method_get == 0 || r.filename.is_null() {
        return 0;
    }
    if inx_site_handles(site, r.filename) == 0 {
        return 0;
    }
    if r.proxyreq != 0 {
        return 0;
    }
    if !r.handler.is_null() && CStr::from_ptr(r.handler).to_bytes() != b"default-handler" {
        return 0;
    }
    if r.regular_file == 0 || (!r.path_info.is_null() && *r.path_info != 0) {
        return 0;
    }
    1
}

fn same_dir(a: &[u8], b: &[u8]) -> bool {
    fn trim(s: &[u8]) -> &[u8] {
        let mut n = s.len();
        while n > 1 && s[n - 1] == b'/' {
            n -= 1;
        }
        &s[..n]
    }
    trim(a) == trim(b)
}

/// 1 when a setting other than `ImageNext On|Off` may be written in the `<Directory>` or `.htaccess`
/// of `dir_path`: only at the document root. `dir_path` NULL (server configuration, virtual host) or
/// no document root known: 1.
#[no_mangle]
pub unsafe extern "C" fn inx_settings_allowed_in(docroot: *const c_char, dir_path: *const c_char) -> c_int {
    if docroot.is_null() || dir_path.is_null() {
        return 1;
    }
    same_dir(CStr::from_ptr(docroot).to_bytes(), CStr::from_ptr(dir_path).to_bytes()) as c_int
}

/// The web server's level for a log line of level `level` (0 error, 1 warn, 2 info, 3 debug), given
/// its four values (`APLOG_ERR`, `APLOG_WARNING`, `APLOG_INFO`, `APLOG_DEBUG`).
#[no_mangle]
pub extern "C" fn inx_log_level(level: c_int, err: c_int, warning: c_int, info: c_int, debug: c_int) -> c_int {
    match level {
        l if l <= 0 => err,
        1 => warning,
        2 => info,
        _ => debug,
    }
}

/// `imagenext-ffi 0.1.0 (core 0.1.0, cache layout 3)`, for the start-up log line.
#[no_mangle]
pub extern "C" fn inx_version() -> *const c_char {
    static V: OnceLock<CString> = OnceLock::new();
    V.get_or_init(|| {
        cstring(format!(
            "{} (core {}, cache layout {})",
            env!("CARGO_PKG_VERSION"),
            imagenext_core::CORE_VERSION,
            settings::LAYOUT_VERSION
        ))
    })
    .as_ptr()
}

#[cfg(test)]
mod tests;
