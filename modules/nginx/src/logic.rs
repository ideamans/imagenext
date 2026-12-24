//! The module's decisions that need no nginx: plain Rust over `imagenext-core` and `std`, so they are
//! tested without an nginx source tree (`modules/nginx/tests-logic`, which includes this file; the
//! module's own crate needs nginx-sys and only builds inside nginx's build).
//!
//! The nginx glue (`module.rs`, `serve.rs`, `conf.rs`, `runtime.rs`) maps request and configuration
//! structures onto these functions and back. Keep this file free of `ngx` and of `crate::` paths.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use imagenext_core::config::{kind_of, Kind};
use imagenext_core::log::LogFormat;
use imagenext_core::{lock, slots, CacheClass, Config, Error, FileStat, Format, Input, RelPath};

// ---------------------------------------------------------------------------
// Requests

/// What was sent (`$imagenext`, the debug header).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    VariantWebp,
    VariantAvif,
    Original,
    OriginalConverting,
}

impl Decision {
    pub fn as_str(self) -> &'static str {
        match self {
            Decision::VariantWebp => "variant-webp",
            Decision::VariantAvif => "variant-avif",
            Decision::Original => "original",
            Decision::OriginalConverting => "original-converting",
        }
    }

    pub fn variant(format: Format) -> Decision {
        match format {
            Format::Webp => Decision::VariantWebp,
            Format::Avif => Decision::VariantAvif,
        }
    }
}

/// The request as the content handler first sees it.
#[derive(Clone, Copy, Debug)]
pub struct RequestView<'a> {
    /// `r->main == r` (not a subrequest).
    pub main: bool,
    /// `GET` or `HEAD`.
    pub get_or_head: bool,
    /// `r->exten`.
    pub extension: &'a [u8],
    /// `imagenext off;` in the location.
    pub location_off: bool,
    /// A context exists already (decided once).
    pub decided: bool,
    /// `r->uri`.
    pub uri: &'a [u8],
}

/// Whether the module decides for this request. Everything else is declined after these
/// comparisons: no `stat`, no headers. Conditional (`If-*`) and `Range` requests are decided too:
/// nginx's filters answer them for the file that is sent.
pub fn eligible(r: &RequestView, extensions: &[Vec<u8>]) -> bool {
    r.main
        && r.get_or_head
        && !r.extension.is_empty()
        && extensions.iter().any(|e| e.eq_ignore_ascii_case(r.extension))
        && !r.location_off
        && !r.decided
        && r.uri.last() != Some(&b'/')
}

/// The cache class as kept in the request context: 0 none, 1 short, 2 long.
pub fn cache_code(c: Option<CacheClass>) -> u8 {
    match c {
        Some(CacheClass::Short) => 1,
        Some(CacheClass::Long) => 2,
        None => 0,
    }
}

pub fn cache_class(code: u8) -> Option<CacheClass> {
    match code {
        1 => Some(CacheClass::Short),
        2 => Some(CacheClass::Long),
        _ => None,
    }
}

/// Why the original is sent (the debug header's `reason`).
pub fn reason_for(convert: bool, vary: bool) -> &'static str {
    match (convert, vary) {
        (true, _) => "not-converted-yet",
        (false, true) => "not-accepted",
        (false, false) => "rejected",
    }
}

/// The original goes out: whether the converter starts after it, and what to say.
/// `convert`: the decision (or a stale cache) wants a conversion; `disk_ok`: `min_free` allows one.
pub fn original_outcome(convert: bool, disk_ok: bool, reason: &'static str) -> (Decision, bool, &'static str) {
    let start = convert && disk_ok;
    let decision = if start {
        Decision::OriginalConverting
    } else {
        Decision::Original
    };
    (decision, start, if convert && !start { "disk-low" } else { reason })
}

/// A current variant goes out. `convert`: another wanted format is not known yet, or the cache is
/// stale: short cache and the converter after it. Returns (decision, cache code, start converter).
pub fn variant_outcome(format: Format, convert: bool, disk_ok: bool) -> (Decision, u8, bool) {
    (
        Decision::variant(format),
        if convert { 1 } else { 2 },
        convert && disk_ok,
    )
}

/// Only these responses get `Vary`, `Cache-Control` and `X-Imagenext` (not errors, not redirects).
pub fn status_gets_headers(status: usize) -> bool {
    matches!(status, 200 | 206 | 304)
}

/// `X-Imagenext` (reference/http, debug header).
pub fn debug_value(decision: Decision, reason: &str) -> String {
    match decision {
        Decision::VariantWebp => "variant=webp".into(),
        Decision::VariantAvif => "variant=avif".into(),
        Decision::OriginalConverting => format!("original; reason={reason}; converting"),
        Decision::Original => format!("original; reason={reason}"),
    }
}

/// The headers the header filter adds, in order.
pub fn response_headers(
    config: &Config,
    decision: Decision,
    reason: &str,
    vary: bool,
    cache: u8,
) -> Vec<(&'static str, String)> {
    let mut h = Vec::new();
    if vary {
        h.push(("Vary", "Accept".to_string()));
    }
    if let Some(v) = cache_class(cache).and_then(|k| config.cache_control(k)) {
        h.push(("Cache-Control", v));
    }
    if config.debug_header {
        h.push(("X-Imagenext", debug_value(decision, reason)));
    }
    h
}

// ---------------------------------------------------------------------------
// Starting the converter

#[derive(Debug, PartialEq, Eq)]
pub enum Probe {
    Free,
    AlreadyConverting,
    Busy,
}

/// Reads the slot files (`jobs` small files) the converter takes, so that a busy site does not
/// fork a converter per request only for it to find every slot taken.
pub fn probe_slots(state_dir: &Path, jobs: usize, rel: &str, now: SystemTime) -> Probe {
    let dir = slots::slots_dir(state_dir);
    let mut busy = 0;
    for n in 0..jobs.max(1) {
        let p = dir.join(format!("{n}.lock"));
        if let Some(h) = lock::read_holder(&p) {
            if lock::stale_reason(&p, &h, now).is_none() {
                if h.path.as_deref() == Some(rel) {
                    return Probe::AlreadyConverting;
                }
                busy += 1;
            }
        }
    }
    if busy >= jobs.max(1) {
        Probe::Busy
    } else {
        Probe::Free
    }
}

/// With every slot busy, whether to start the converter anyway: the original looks like one a deploy rewrote
/// without changing (its variants carry another time), and no re-stamp of the site runs. The converter re-stamps
/// it and the site without a slot (`restamp.sweep`), or gives up when it needs a real conversion.
pub fn start_when_busy(config: &Config, rel: &str, file: &Path, now: SystemTime) -> bool {
    let (Ok(rel), Some(original)) = (RelPath::parse(rel), FileStat::of(file)) else {
        return false;
    };
    slots::worth_starting_when_busy(config, &rel, &original, now)
}

/// A converter started for the same original is not started again within this time: it takes a
/// slot within milliseconds, after which the slots say "already converting".
pub const RESPAWN_AFTER: Duration = Duration::from_secs(2);

/// The originals a converter was started for a moment ago (per worker).
#[derive(Default)]
pub struct Recent {
    started: HashMap<Vec<u8>, Instant>,
}

impl Recent {
    /// Keyed by the original's identity (`rel`, mtime, size): a replaced original is never held back.
    pub fn key(rel: &[u8], identity: Option<(i64, i64, u64)>) -> Vec<u8> {
        let mut key = rel.to_vec();
        if let Some((s, ns, size)) = identity {
            key.extend_from_slice(format!("\0{s}.{ns}\0{size}").as_bytes());
        }
        key
    }

    pub fn held_back(&self, key: &[u8], now: Instant) -> bool {
        self.started
            .get(key)
            .is_some_and(|t| now.duration_since(*t) < RESPAWN_AFTER)
    }

    pub fn started(&mut self, key: Vec<u8>, now: Instant) {
        if self.started.len() > 4096 {
            self.started.clear();
        }
        self.started.insert(key, now);
    }

    /// Forgets what is past [`RESPAWN_AFTER`] (called now and then).
    pub fn prune(&mut self, now: Instant) {
        self.started.retain(|_, t| now.duration_since(*t) < RESPAWN_AFTER);
    }

    pub fn len(&self) -> usize {
        self.started.len()
    }

    pub fn is_empty(&self) -> bool {
        self.started.is_empty()
    }
}

// ---------------------------------------------------------------------------
// Logging

/// A text log line without the time stamp and level (nginx writes both); JSON lines unchanged.
pub fn error_log_line(format: LogFormat, line: &str) -> &str {
    match format {
        LogFormat::Text => line
            .split_once(' ')
            .and_then(|(_, rest)| rest.trim_start().split_once(' '))
            .map(|(_, rest)| rest.trim_start())
            .unwrap_or(line),
        LogFormat::Json => line,
    }
}

// ---------------------------------------------------------------------------
// Configuration

pub fn message(e: &Error) -> String {
    match e {
        Error::Config(m) => m.clone(),
        other => other.to_string(),
    }
}

/// The settings of one `imagenext { }` block as they are read.
#[derive(Default)]
pub struct BlockInput {
    pub input: Input,
    /// The nested group being read (`webp`, `avif`, `log`).
    pub group: Option<&'static str>,
    /// Keys and groups set so far (duplicates are errors, as nginx's own directives).
    pub set: Vec<String>,
}

impl BlockInput {
    /// Opens `webp { }`, `avif { }` or `log { }`.
    pub fn open_group(&mut self, name: &[u8]) -> Result<&'static str, String> {
        let name: &'static str = match name {
            b"webp" => "webp",
            b"avif" => "avif",
            b"log" => "log",
            other => return Err(format!("unknown group \"{}\"", String::from_utf8_lossy(other))),
        };
        if self.set.iter().any(|k| k == name) {
            return Err(format!("\"{name}\" block is duplicate in imagenext"));
        }
        self.set.push(name.to_string());
        self.group = Some(name);
        Ok(name)
    }

    pub fn close_group(&mut self) {
        self.group = None;
    }

    /// One setting: `policy smallest;`, `exclude a/** b/**;`, `quality 80;` (in a group).
    pub fn set(&mut self, name: &[u8], values: &[&[u8]]) -> Result<(), String> {
        let name = String::from_utf8_lossy(name).into_owned();
        let key = match self.group {
            Some(g) => format!("{g}.{name}"),
            None => name.clone(),
        };
        let Some(kind) = kind_of(&key) else {
            let where_ = self
                .group
                .map(|g| format!("{g} {{ }}"))
                .unwrap_or_else(|| "imagenext { }".into());
            return Err(format!("unknown setting \"{name}\" in {where_}"));
        };
        let mut v = Vec::with_capacity(values.len());
        for a in values {
            match std::str::from_utf8(a) {
                Ok(s) => v.push(s),
                Err(_) => return Err(format!("\"{key}\": the value is not UTF-8")),
            }
        }
        if kind != Kind::List && v.len() != 1 {
            return Err(format!("\"{key}\" takes one value"));
        }
        if self.set.contains(&key) {
            return Err(format!("\"{key}\" is duplicate"));
        }
        self.input.set(&key, &v.join(" ")).map_err(|e| message(&e))?;
        self.set.push(key);
        Ok(())
    }
}

/// `imagenext <value>;` in a location: only `off`.
pub fn location_value(v: &[u8]) -> Result<bool, String> {
    if v.eq_ignore_ascii_case(b"off") {
        Ok(true)
    } else {
        Err(
            "only \"imagenext off;\" may be written in a location; enable the module with an \
             \"imagenext { }\" block in the server"
                .into(),
        )
    }
}

/// `imagenext off;` inherits from the enclosing location unless set.
pub fn merge_off(prev: Option<bool>, conf: Option<bool>) -> Option<bool> {
    conf.or(prev)
}

/// The block's `root`, else the server's, else the `http` block's (as written, before nginx's
/// merge gives a server without one the default `html`).
pub fn pick_root<P: Clone>(
    server: Result<Option<P>, String>,
    http: Result<Option<P>, String>,
) -> Result<Option<P>, String> {
    match server {
        Ok(None) => http,
        other => other,
    }
}

/// Two servers on one state directory must agree, or each reload would rewrite the other's
/// `effective.toml`. Returns the indexes of the first pair that differs.
pub fn conflicting_state_dirs(configs: &[&Config]) -> Option<(usize, usize)> {
    for (i, a) in configs.iter().enumerate() {
        for (j, b) in configs[..i].iter().enumerate() {
            if a.state_dir == b.state_dir
                && imagenext_core::effective::render(a) != imagenext_core::effective::render(b)
            {
                return Some((j, i));
            }
        }
    }
    None
}

#[cfg(test)]
#[path = "logic_tests.rs"]
mod tests;
