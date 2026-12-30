//! Logging shared by every form (`docs/en/reference/logging.md`): the same
//! events and fields everywhere, `text` or `json` (JSON Lines), level
//! filtering, a file with size rotation, and identical errors folded into one
//! line per minute with a count.
//!
//! ```
//! use imagenext_core::log::{Event, Logger, LogLevel, LogFormat, Sink};
//! let log = Logger::new("batch", LogLevel::Info, LogFormat::Text, Sink::Stderr);
//! log.emit(Event::info("run.start").field("trigger", "run"));
//! ```
//!
//! The destination is chosen by the form: stderr (batch, watch, server),
//! a file (`log.file`, PHP's `<state_dir>/log/imagenext.log`), or a callback
//! (the modules hand lines to the web server's error log).

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::Config;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
}

impl LogLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            LogLevel::Error => "error",
            LogLevel::Warn => "warn",
            LogLevel::Info => "info",
            LogLevel::Debug => "debug",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    #[default]
    Text,
    Json,
}

/// The events of `reference/logging.md`, as constants to avoid typos.
pub mod events {
    pub const CONVERT_DONE: &str = "convert.done";
    pub const CONVERT_FAILED: &str = "convert.failed";
    pub const CONVERT_RETRY: &str = "convert.retry";
    pub const CONVERT_CHANGED: &str = "convert.changed";
    /// A deploy rewrote the original without changing it: variants re-stamped, not converted.
    pub const CONVERT_UNCHANGED: &str = "convert.unchanged";
    /// After a deploy: every original whose only change is its time re-stamped at once (a converter, no slot).
    pub const RESTAMP_SWEEP: &str = "restamp.sweep";
    pub const CONVERT_SPAWN_FAILED: &str = "convert.spawn_failed";
    pub const CONVERT_BUSY: &str = "convert.busy";
    pub const RUN_START: &str = "run.start";
    pub const RUN_SUMMARY: &str = "run.summary";
    pub const PRUNE: &str = "prune";
    pub const CONFIG_STALE: &str = "config.stale";
    pub const STORE_ERROR: &str = "store.error";
    pub const CACHE_LAYOUT: &str = "cache.layout";
    pub const STATE_MISMATCH: &str = "state.mismatch";
    pub const DISK_LOW: &str = "disk.low";
    pub const DISK_OK: &str = "disk.ok";
    pub const LOCK_STALE: &str = "lock.stale";
    pub const FS_ERROR: &str = "fs.error";
    pub const PATH_REJECTED: &str = "path.rejected";
    pub const SERVE_DECISION: &str = "serve.decision";
    pub const START: &str = "start";
    pub const STOP: &str = "stop";
    pub const WATCH_OVERFLOW: &str = "watch.overflow";
    pub const WATCH_LIMIT: &str = "watch.limit";
    pub const WATCH_UNSUPPORTED: &str = "watch.unsupported";
}

/// One log line before formatting.
#[derive(Debug, Clone)]
pub struct Event {
    pub level: LogLevel,
    pub name: &'static str,
    /// Fields in order (`path`, `format`, `outcome`, `error`, …).
    pub fields: Vec<(&'static str, Value)>,
    /// The text form's message; when `None` the fields are printed as `k=v`.
    pub text: Option<String>,
}

impl Event {
    pub fn new(level: LogLevel, name: &'static str) -> Event {
        Event {
            level,
            name,
            fields: Vec::new(),
            text: None,
        }
    }
    pub fn error(name: &'static str) -> Event {
        Event::new(LogLevel::Error, name)
    }
    pub fn warn(name: &'static str) -> Event {
        Event::new(LogLevel::Warn, name)
    }
    pub fn info(name: &'static str) -> Event {
        Event::new(LogLevel::Info, name)
    }
    pub fn debug(name: &'static str) -> Event {
        Event::new(LogLevel::Debug, name)
    }
    /// Adds a field (`path`, `format`, `outcome`, `bytes_before`, `error`, …).
    pub fn field(mut self, key: &'static str, v: impl Into<Value>) -> Event {
        self.fields.push((key, v.into()));
        self
    }
    pub fn path(self, rel: impl std::fmt::Display) -> Event {
        self.field("path", rel.to_string())
    }
    pub fn err(self, e: impl std::fmt::Display) -> Event {
        self.field("error", e.to_string())
    }
    /// Replaces the `k=v` rendering of the text form.
    pub fn text(mut self, t: impl Into<String>) -> Event {
        self.text = Some(t.into());
        self
    }
    fn get(&self, key: &str) -> Option<&Value> {
        self.fields.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }
}

/// Where lines go.
pub enum Sink {
    Stderr,
    /// Appended to a file, rotated at `max_bytes`, keeping `keep` old files
    /// (`imagenext.log.1` … `.N`).
    File {
        path: PathBuf,
        max_bytes: u64,
        keep: u32,
    },
    /// Each formatted line (without newline) with its level: the modules pass
    /// it to the web server's error log.
    Callback(LineCallback),
    /// Kept in memory (tests).
    Memory(Arc<Mutex<Vec<String>>>),
    Null,
}

/// A module's error-log writer.
pub type LineCallback = Box<dyn Fn(LogLevel, &str) + Send + Sync>;

type Clock = Arc<dyn Fn() -> SystemTime + Send + Sync>;

/// How long identical errors are folded into one line.
pub const FOLD_WINDOW: Duration = Duration::from_secs(60);

struct Folded {
    window_start: SystemTime,
    suppressed: u64,
    last: Event,
}

struct Inner {
    form: String,
    level: LogLevel,
    format: LogFormat,
    sink: Mutex<Sink>,
    folded: Mutex<HashMap<String, Folded>>,
    clock: Clock,
}

/// A cheap, cloneable logger.
#[derive(Clone)]
pub struct Logger(Arc<Inner>);

impl std::fmt::Debug for Logger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Logger({}, {:?})", self.0.form, self.0.level)
    }
}

impl Default for Logger {
    fn default() -> Self {
        Logger::null()
    }
}

impl Logger {
    /// `form`: `watch`, `batch`, `server`, `php`, `apache` or `nginx`.
    pub fn new(form: &str, level: LogLevel, format: LogFormat, sink: Sink) -> Logger {
        Logger(Arc::new(Inner {
            form: form.to_string(),
            level,
            format,
            sink: Mutex::new(sink),
            folded: Mutex::new(HashMap::new()),
            clock: Arc::new(SystemTime::now),
        }))
    }

    /// From the `[log]` settings: `log.file` when set, otherwise `default`
    /// (the form's own destination: stderr, PHP's log file, a callback).
    pub fn from_config(form: &str, config: &Config, default: Sink) -> Logger {
        let sink = match &config.log.file {
            Some(path) => Sink::File {
                path: path.clone(),
                max_bytes: config.log.max_size_mb.saturating_mul(1024 * 1024),
                keep: config.log.keep,
            },
            None => default,
        };
        Logger::new(form, config.log.level, config.log.format, sink)
    }

    /// Discards everything.
    pub fn null() -> Logger {
        Logger::new("", LogLevel::Error, LogFormat::Text, Sink::Null)
    }

    /// A logger that keeps lines in memory, and the lines (tests).
    pub fn memory(form: &str, level: LogLevel, format: LogFormat) -> (Logger, Arc<Mutex<Vec<String>>>) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        (Logger::new(form, level, format, Sink::Memory(lines.clone())), lines)
    }

    /// Replaces the clock (tests).
    pub fn with_clock(self, clock: impl Fn() -> SystemTime + Send + Sync + 'static) -> Logger {
        let inner = Arc::try_unwrap(self.0).unwrap_or_else(|_| panic!("with_clock before cloning the logger"));
        Logger(Arc::new(Inner {
            clock: Arc::new(clock),
            ..inner
        }))
    }

    pub fn enabled(&self, level: LogLevel) -> bool {
        level <= self.0.level && !matches!(*self.0.sink.lock().unwrap(), Sink::Null)
    }

    /// Writes an event. Errors and warnings with an `error` field are folded:
    /// the first one is written, identical ones (same event, path and error)
    /// within a minute are counted and written once the minute is over, with
    /// `repeated=<n>`.
    pub fn emit(&self, ev: Event) {
        if !self.enabled(ev.level) {
            return;
        }
        let now = (self.0.clock)();
        if ev.level <= LogLevel::Warn && ev.get("error").is_some() {
            let key = format!(
                "{}\u{0}{}\u{0}{}",
                ev.name,
                ev.get("path").map(|v| v.to_string()).unwrap_or_default(),
                ev.get("error").map(|v| v.to_string()).unwrap_or_default()
            );
            let mut folded = self.0.folded.lock().unwrap();
            match folded.get_mut(&key) {
                Some(f) if now.duration_since(f.window_start).is_ok_and(|d| d < FOLD_WINDOW) => {
                    f.suppressed += 1;
                    f.last = ev;
                    return;
                }
                Some(f) => {
                    // The window is over: report what was folded, then this one.
                    let n = f.suppressed;
                    f.window_start = now;
                    f.suppressed = 0;
                    f.last = ev.clone();
                    drop(folded);
                    let ev = if n > 0 { ev.field("repeated", n) } else { ev };
                    self.write(&ev, now);
                    return;
                }
                None => {
                    folded.insert(
                        key,
                        Folded {
                            window_start: now,
                            suppressed: 0,
                            last: ev.clone(),
                        },
                    );
                }
            }
        }
        self.write(&ev, now);
    }

    /// Writes the counts of folded errors whose minute is over (call it from
    /// a periodic tick and at exit with `all = true`).
    pub fn flush(&self, all: bool) {
        let now = (self.0.clock)();
        let mut out = Vec::new();
        {
            let mut folded = self.0.folded.lock().unwrap();
            folded.retain(|_, f| {
                let over = all || now.duration_since(f.window_start).is_ok_and(|d| d >= FOLD_WINDOW);
                if over && f.suppressed > 0 {
                    out.push(f.last.clone().field("repeated", f.suppressed));
                }
                !over
            });
        }
        for ev in out {
            self.write(&ev, now);
        }
    }

    pub fn error(&self, name: &'static str, e: impl std::fmt::Display) {
        self.emit(Event::error(name).err(e));
    }

    fn write(&self, ev: &Event, now: SystemTime) {
        let line = self.format(ev, now);
        let mut sink = self.0.sink.lock().unwrap();
        match &mut *sink {
            Sink::Stderr => {
                let _ = writeln!(std::io::stderr(), "{line}");
            }
            Sink::File { path, max_bytes, keep } => {
                if let Err(e) = append_rotating(path, &line, *max_bytes, *keep) {
                    // Once per process: a log that cannot be written must not go unnoticed, nor flood stderr.
                    static TOLD: std::sync::Once = std::sync::Once::new();
                    TOLD.call_once(|| {
                        let _ = writeln!(std::io::stderr(), "imagenext: log.file {}: {e}", path.display());
                    });
                }
            }
            Sink::Callback(f) => f(ev.level, &line),
            Sink::Memory(v) => v.lock().unwrap().push(line),
            Sink::Null => {}
        }
    }

    /// Formats an event as one line, without the newline.
    pub fn format(&self, ev: &Event, now: SystemTime) -> String {
        let ts = rfc3339(now);
        match self.0.format {
            LogFormat::Json => {
                let mut m = Map::new();
                m.insert("ts".into(), Value::String(ts));
                m.insert("level".into(), Value::String(ev.level.as_str().into()));
                m.insert("event".into(), Value::String(ev.name.into()));
                if !self.0.form.is_empty() {
                    m.insert("form".into(), Value::String(self.0.form.clone()));
                }
                for (k, v) in &ev.fields {
                    m.insert((*k).into(), v.clone());
                }
                Value::Object(m).to_string()
            }
            LogFormat::Text => {
                let level = ev.level.as_str().to_ascii_uppercase();
                let mut s = format!("{ts} {level:<5} {:<13}", ev.name);
                let body = match &ev.text {
                    Some(t) => {
                        let mut t = t.clone();
                        if let Some(n) = ev.get("repeated") {
                            t.push_str(&format!(" repeated={n}"));
                        }
                        t
                    }
                    None => {
                        let mut parts = Vec::new();
                        if let Some(Value::String(p)) = ev.get("path") {
                            parts.push(p.clone());
                        }
                        for (k, v) in &ev.fields {
                            if *k == "path" {
                                continue;
                            }
                            parts.push(format!("{k}={}", text_value(v)));
                        }
                        parts.join(" ")
                    }
                };
                if !body.is_empty() {
                    s.push(' ');
                    s.push_str(&body);
                }
                escape_controls(s.trim_end())
            }
        }
    }
}

/// Escapes control characters (and Unicode line breaks) so that one event is always one line: paths and error
/// messages come from requests and files, and a raw newline in them would forge a line in the text log.
fn escape_controls(s: &str) -> String {
    if !s.chars().any(needs_escape) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if needs_escape(c) => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Controls, line and paragraph separators, and the bidirectional overrides and isolates (which can make a line
/// read differently: `x<U+202E>gnp.exe.png`).
fn needs_escape(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn text_value(v: &Value) -> String {
    match v {
        Value::String(s) if s.is_empty() || s.contains([' ', '"', '=']) => format!("{s:?}"),
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(text_value).collect::<Vec<_>>().join(","),
        other => other.to_string(),
    }
}

/// Appends a line, rotating first when the file would exceed `max_bytes`.
fn append_rotating(path: &Path, line: &str, max_bytes: u64, keep: u32) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    #[cfg(unix)]
    if crate::perms::is_root() {
        return append_as_root(path, line, max_bytes, keep);
    }
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if must_rotate(len, line, max_bytes) {
        rotate(path, keep);
    }
    let mut f: File = open_log(path)?;
    f.write_all(format!("{line}\n").as_bytes())
}

fn must_rotate(len: u64, line: &str, max_bytes: u64) -> bool {
    len > 0 && len + line.len() as u64 + 1 > max_bytes
}

/// [`append_rotating`] for root. The log's directory may belong to the web server's user, who could put a symbolic or
/// hard link to a file of root's in the log's place: everything goes through the open directory, and such a link is an
/// error ([`crate::safefs::open_append_for_root`]).
#[cfg(unix)]
fn append_as_root(path: &Path, line: &str, max_bytes: u64, keep: u32) -> std::io::Result<()> {
    use crate::safefs;
    let path = std::path::absolute(path)?;
    let mut f = safefs::open_append_for_root(&path, 0o660)?;
    let md = f.metadata()?;
    if md.is_file() && must_rotate(md.len(), line, max_bytes) {
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(std::io::ErrorKind::InvalidInput.into());
        };
        let dir = safefs::open_dir_for_root(dir)?;
        let nth = |n: u32| match n {
            0 => PathBuf::from(name),
            n => numbered(Path::new(name), n),
        };
        let _ = safefs::unlink_at(&dir, nth(keep).as_os_str());
        for n in (0..keep).rev() {
            let _ = safefs::rename_at(&dir, nth(n).as_os_str(), nth(n + 1).as_os_str());
        }
        f = safefs::open_append_for_root(&path, 0o660)?;
    }
    f.write_all(format!("{line}\n").as_bytes())
}

/// Opens the log for appending. A new file gets `0660` whatever the umask, as
/// every file of `state_dir` does (PHP's log lives there; the converters that
/// share it run as the same user or group).
fn open_log(path: &Path) -> std::io::Result<File> {
    let existed = path.exists();
    let f = OpenOptions::new().create(true).append(true).open(path)?;
    #[cfg(unix)]
    if !existed {
        use std::os::unix::fs::PermissionsExt;
        let _ = f.set_permissions(std::fs::Permissions::from_mode(0o660));
    }
    #[cfg(not(unix))]
    let _ = existed;
    Ok(f)
}

fn numbered(path: &Path, n: u32) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(format!(".{n}"));
    PathBuf::from(s)
}

fn rotate(path: &Path, keep: u32) {
    if keep == 0 {
        let _ = std::fs::remove_file(path);
        return;
    }
    let _ = std::fs::remove_file(numbered(path, keep));
    for n in (1..keep).rev() {
        let _ = std::fs::rename(numbered(path, n), numbered(path, n + 1));
    }
    let _ = std::fs::rename(path, numbered(path, 1));
}

/// RFC 3339 in UTC, whole seconds: `2026-11-29T10:12:03Z`.
pub fn rfc3339(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Howard Hinnant's days -> (year, month, day).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_764_411_123; // 2025-11-29T10:12:03Z

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn timestamps() {
        assert_eq!(rfc3339(at(0)), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(at(T0)), "2025-11-29T10:12:03Z");
        assert_eq!(rfc3339(at(951_782_400)), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn text_and_json() {
        let (log, lines) = Logger::memory("batch", LogLevel::Info, LogFormat::Json);
        let log = log.with_clock(|| at(T0));
        log.emit(
            Event::info(events::CONVERT_DONE)
                .path("img/photo.jpg")
                .field("format", "webp")
                .field("outcome", "adopted")
                .field("bytes_before", 175094)
                .field("notes", vec!["ExifDropped", "IccKept"]),
        );
        log.emit(Event::debug(events::SERVE_DECISION)); // filtered
        let l = lines.lock().unwrap();
        assert_eq!(l.len(), 1);
        let v: Value = serde_json::from_str(&l[0]).unwrap();
        assert_eq!(v["ts"], "2025-11-29T10:12:03Z");
        assert_eq!(v["event"], "convert.done");
        assert_eq!(v["form"], "batch");
        assert_eq!(v["level"], "info");
        assert_eq!(v["bytes_before"], 175094);
        assert!(l[0].starts_with("{\"ts\""), "ts first: {}", l[0]);

        let (log, lines) = Logger::memory("watch", LogLevel::Debug, LogFormat::Text);
        let log = log.with_clock(|| at(T0));
        log.emit(
            Event::warn(events::CONVERT_FAILED)
                .path("img/broken.png")
                .field("format", "webp")
                .err("decode failed: PNG"),
        );
        log.emit(Event::info(events::RUN_START).text("trigger=start"));
        let l = lines.lock().unwrap();
        assert_eq!(
            l[0],
            "2025-11-29T10:12:03Z WARN  convert.failed img/broken.png format=webp error=\"decode failed: PNG\""
        );
        assert_eq!(l[1], "2025-11-29T10:12:03Z INFO  run.start     trigger=start");
    }

    #[test]
    fn identical_errors_are_folded_per_minute() {
        let now = Arc::new(Mutex::new(T0));
        let n2 = now.clone();
        let (log, lines) = Logger::memory("server", LogLevel::Info, LogFormat::Json);
        let log = log.with_clock(move || at(*n2.lock().unwrap()));
        for _ in 0..50 {
            log.error(events::STORE_ERROR, "MDB_CORRUPTED");
        }
        log.error(events::STORE_ERROR, "another error");
        assert_eq!(lines.lock().unwrap().len(), 2, "first of each, the rest folded");
        *now.lock().unwrap() += 61;
        log.error(events::STORE_ERROR, "MDB_CORRUPTED");
        {
            let l = lines.lock().unwrap();
            assert_eq!(l.len(), 3);
            let v: Value = serde_json::from_str(&l[2]).unwrap();
            assert_eq!(v["repeated"], 49);
        }
        log.error(events::STORE_ERROR, "MDB_CORRUPTED");
        log.flush(true);
        let l = lines.lock().unwrap();
        assert_eq!(l.len(), 4, "{l:?}");
        assert!(l[3].contains("\"repeated\":1"));
    }

    #[test]
    fn file_rotation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log/imagenext.log");
        let log = Logger::new(
            "php",
            LogLevel::Info,
            LogFormat::Text,
            Sink::File {
                path: path.clone(),
                max_bytes: 200,
                keep: 2,
            },
        );
        for i in 0..20 {
            log.emit(Event::info(events::PRUNE).path(format!("img/{i:03}.jpg")));
        }
        assert!(std::fs::metadata(&path).unwrap().len() <= 200);
        assert!(numbered(&path, 1).exists() && numbered(&path, 2).exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o660, "new log files are 0660, not umask-dependent");
        }
        assert!(!numbered(&path, 3).exists(), "only `keep` rotated files");
        let last = std::fs::read_to_string(&path).unwrap();
        assert!(last.contains("img/019.jpg"));
    }

    #[test]
    fn levels_filter_and_null_is_quiet() {
        let all = [LogLevel::Error, LogLevel::Warn, LogLevel::Info, LogLevel::Debug];
        for (n, level) in all.iter().enumerate() {
            let (log, lines) = Logger::memory("batch", *level, LogFormat::Text);
            for l in all {
                assert_eq!(log.enabled(l), l <= *level);
                log.emit(Event::new(l, events::RUN_START));
            }
            assert_eq!(lines.lock().unwrap().len(), n + 1, "{level:?}");
        }
        let null = Logger::default();
        assert!(!null.enabled(LogLevel::Error), "the null logger formats nothing");
        null.error(events::STORE_ERROR, "x");
        assert_eq!(
            format!("{:?}", Logger::memory("php", LogLevel::Warn, LogFormat::Json).0),
            "Logger(php, Warn)"
        );
        assert_eq!(LogLevel::Debug.as_str(), "debug");
    }

    #[test]
    fn callbacks_get_the_level_and_the_line() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let g = got.clone();
        let log = Logger::new(
            "nginx",
            LogLevel::Warn,
            LogFormat::Text,
            Sink::Callback(Box::new(move |level, line| {
                g.lock().unwrap().push((level, line.to_string()))
            })),
        )
        .with_clock(|| at(T0));
        log.emit(Event::info(events::RUN_START));
        log.emit(Event::warn(events::DISK_LOW).field("free", 1));
        let got = got.lock().unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, LogLevel::Warn);
        assert_eq!(got[0].1, "2025-11-29T10:12:03Z WARN  disk.low      free=1");
        assert!(!got[0].1.contains('\n'));
    }

    #[test]
    fn text_values_are_quoted_when_needed() {
        let (log, lines) = Logger::memory("", LogLevel::Info, LogFormat::Text);
        let log = log.with_clock(|| at(0));
        log.emit(
            Event::info(events::PRUNE)
                .field("empty", "")
                .field("spaced", "a b")
                .field("eq", "k=v")
                .field("list", vec!["A", "b c"])
                .field("n", 3)
                .field("yes", true)
                .field("none", Value::Null),
        );
        log.emit(Event::info(events::PRUNE));
        let l = lines.lock().unwrap();
        assert_eq!(
            l[0],
            "1970-01-01T00:00:00Z INFO  prune         empty=\"\" spaced=\"a b\" eq=\"k=v\" list=A,\"b c\" n=3 yes=true none=null"
        );
        assert_eq!(l[1], "1970-01-01T00:00:00Z INFO  prune", "no trailing spaces");
        // JSON without a form has no `form` key.
        let (log, lines) = Logger::memory("", LogLevel::Info, LogFormat::Json);
        log.emit(Event::info(events::PRUNE));
        let v: Value = serde_json::from_str(&lines.lock().unwrap()[0]).unwrap();
        assert!(v.get("form").is_none());
    }

    #[test]
    fn text_lines_cannot_be_forged() {
        let (log, lines) = Logger::memory("", LogLevel::Info, LogFormat::Text);
        let log = log.with_clock(|| at(0));
        log.emit(
            Event::warn(events::CONVERT_FAILED)
                .path("a.jpg\n1970-01-01T00:00:00Z ERROR forged\r\u{1b}[2J\u{2028}.jpg")
                .field("error", "bad\nline"),
        );
        log.emit(Event::info(events::RUN_START).text("x\ny\tz"));
        log.emit(Event::info(events::RUN_START).text("a\u{202e}gnp.exe.png \u{2066}é"));
        let l = lines.lock().unwrap();
        assert_eq!(
            l[0],
            "1970-01-01T00:00:00Z WARN  convert.failed a.jpg\\n1970-01-01T00:00:00Z ERROR forged\\r\\u{1b}[2J\\u{2028}.jpg \
             error=bad\\nline"
        );
        assert_eq!(l[1], "1970-01-01T00:00:00Z INFO  run.start     x\\ny\\tz");
        assert_eq!(
            l[2],
            "1970-01-01T00:00:00Z INFO  run.start     a\\u{202e}gnp.exe.png \\u{2066}é"
        );
    }

    #[test]
    fn folding_survives_a_clock_set_back_and_only_folds_errors() {
        let now = Arc::new(Mutex::new(T0));
        let n2 = now.clone();
        let (log, lines) = Logger::memory("server", LogLevel::Info, LogFormat::Text);
        let log = log.with_clock(move || at(*n2.lock().unwrap()));
        log.emit(
            Event::warn(events::CONVERT_FAILED)
                .path("a.jpg")
                .err("bad")
                .text("failed"),
        );
        log.emit(
            Event::warn(events::CONVERT_FAILED)
                .path("a.jpg")
                .err("bad")
                .text("failed"),
        );
        // Another path is another error.
        log.emit(
            Event::warn(events::CONVERT_FAILED)
                .path("b.jpg")
                .err("bad")
                .text("failed"),
        );
        // Warnings without an error, and infos, are never folded.
        log.emit(Event::warn(events::DISK_LOW));
        log.emit(Event::warn(events::DISK_LOW));
        log.emit(Event::info(events::PRUNE).err("x"));
        log.emit(Event::info(events::PRUNE).err("x"));
        assert_eq!(lines.lock().unwrap().len(), 6);
        // The clock goes back an hour: the window is over, not stuck.
        *now.lock().unwrap() -= 3600;
        log.emit(
            Event::warn(events::CONVERT_FAILED)
                .path("a.jpg")
                .err("bad")
                .text("failed"),
        );
        let l = lines.lock().unwrap();
        assert_eq!(l.len(), 7);
        assert!(l[6].ends_with("failed repeated=1"), "{}", l[6]);
        drop(l);
        // A flush before the window ends reports nothing yet.
        log.emit(Event::warn(events::CONVERT_FAILED).path("a.jpg").err("bad"));
        log.flush(false);
        assert_eq!(lines.lock().unwrap().len(), 7);
        *now.lock().unwrap() += 60;
        log.flush(false);
        let l = lines.lock().unwrap();
        assert_eq!(l.len(), 8);
        assert!(l[7].contains("repeated=1"), "{}", l[7]);
    }

    #[test]
    fn the_config_picks_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let text = format!(
            "root = \"/var/www/html\"\n[log]\nfile = \"{}\"\nlevel = \"warn\"\nformat = \"json\"\nmax_size_mb = 1\nkeep = 0\n",
            dir.path().join("x.log").display()
        );
        let c = Config::parse(
            crate::Form::Batch,
            &text,
            Path::new("/"),
            &crate::Platform::for_os(crate::platform::Os::Linux),
        )
        .unwrap();
        let log = Logger::from_config("batch", &c, Sink::Null);
        log.emit(Event::info(events::RUN_START));
        log.emit(Event::warn(events::DISK_LOW));
        let body = std::fs::read_to_string(dir.path().join("x.log")).unwrap();
        assert_eq!(body.lines().count(), 1);
        assert!(body.contains("\"level\":\"warn\""));
        // No file: the form's default.
        let c2 = Config::parse(
            crate::Form::Batch,
            "root = \"/var/www/html\"\n",
            Path::new("/"),
            &crate::Platform::for_os(crate::platform::Os::Linux),
        )
        .unwrap();
        assert!(!Logger::from_config("batch", &c2, Sink::Null).enabled(LogLevel::Error));
    }

    #[test]
    fn keep_zero_drops_the_old_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.log");
        let log = Logger::new(
            "php",
            LogLevel::Info,
            LogFormat::Text,
            Sink::File {
                path: path.clone(),
                max_bytes: 100,
                keep: 0,
            },
        );
        for i in 0..10 {
            log.emit(Event::info(events::PRUNE).path(format!("img/{i:03}.jpg")));
        }
        assert!(!numbered(&path, 1).exists());
        assert!(std::fs::read_to_string(&path).unwrap().contains("img/009.jpg"));
        assert!(std::fs::metadata(&path).unwrap().len() <= 100);
    }
}
