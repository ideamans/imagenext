//! The settings, as `docs/en/reference/configuration.md` describes them.
//!
//! Same keys everywhere, per-form syntax, per-form defaults, no shared file:
//!
//! * Watch, batch and the server read TOML ([`Config::load`]); the batch can also
//!   run from `--root [--cache] [--state]` alone ([`Config::from_root`]).
//! * The Apache and nginx modules parse their directives themselves and fill an
//!   [`Input`] with [`Input::set`] (`ImageNextWebpQuality 80` ->
//!   `set("webp.quality", "80")`), then call [`Config::from_input`].
//! * PHP writes `<state_dir>/effective.toml` itself; the bundled batch reads it.
//!
//! Every form's defaults are filled in here ([`Form`], [`Platform`]). Unknown
//! keys are errors, and so are the keys of another form (`inventory` in
//! `batch.toml`, `listen` in `watch.toml`): a setting that is silently ignored
//! is a typo nobody notices. The one exception is `<state_dir>/effective.toml`,
//! which names the form it was written for (`form = "nginx"`) and which
//! `imagenext-batch` accepts from any form.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

use crate::duration::Seconds;
use crate::error::{Error, Result};
use crate::log::{LogFormat, LogLevel};
use crate::platform::{site_name, site_name_for_origin, Os, Platform};
use crate::size::{Mode, Size};

/// Which product reads the settings. The defaults depend on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Form {
    Watch,
    Batch,
    /// `imagenext-server` without `origin`.
    ServerLocal,
    /// `imagenext-server` with `origin`. Loading a server file with either
    /// server form gives the right one: `origin` decides.
    ServerProxy,
    Php,
    ApacheModule,
    NginxModule,
}

impl Form {
    /// The name in logs (`form` field) and in `effective.toml`.
    pub fn name(self) -> &'static str {
        match self {
            Form::Watch => "watch",
            Form::Batch => "batch",
            Form::ServerLocal | Form::ServerProxy => "server",
            Form::Php => "php",
            Form::ApacheModule => "apache",
            Form::NginxModule => "nginx",
        }
    }

    /// The inverse of [`Form::name`]; `"server"` is [`Form::ServerLocal`]
    /// (resolution switches to proxy mode when `origin` is set).
    pub fn from_name(s: &str) -> Option<Form> {
        Some(match s {
            "watch" => Form::Watch,
            "batch" => Form::Batch,
            "server" => Form::ServerLocal,
            "php" => Form::Php,
            "apache" => Form::ApacheModule,
            "nginx" => Form::NginxModule,
            _ => return None,
        })
    }

    /// The default file name in the configuration directory, for the forms
    /// that read a TOML file.
    pub fn config_file_name(self) -> Option<&'static str> {
        match self {
            Form::Watch => Some("watch.toml"),
            Form::Batch => Some("batch.toml"),
            Form::ServerLocal | Form::ServerProxy => Some("server.toml"),
            _ => None,
        }
    }

    pub fn is_server(self) -> bool {
        matches!(self, Form::ServerLocal | Form::ServerProxy)
    }

    /// True for the forms whose variants the web server serves itself from
    /// `<root>/imagenext` (or PHP's `imagenext/cache`).
    pub fn cache_in_root_by_default(self) -> bool {
        matches!(self, Form::Watch | Form::Batch | Form::Php)
    }
}

#[allow(non_upper_case_globals)]
impl Form {
    /// Alias for loading a server file: `origin` decides the mode.
    pub const Server: Form = Form::ServerLocal;
}

/// Which formats to produce.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Policy {
    /// WebP only: fast to encode, GIF included.
    #[default]
    Webp,
    /// AVIF only: usually smaller, slow to encode, GIF served as is.
    Avif,
    /// Both are encoded; the WebP is kept, the AVIF only when it is smaller
    /// than the WebP (else it gets a mark).
    Smallest,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum AvifPreset {
    #[default]
    Balanced,
    Compact,
    Fast,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum IccPolicy {
    #[default]
    Keep,
    ConvertToSrgb,
}

/// Whether the record database (LMDB) is used on top of the files.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Records {
    #[default]
    Auto,
    Off,
}

/// PHP: whether `imagenext.php` starts its converter after responses.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Background {
    #[default]
    Auto,
    Off,
}

/// PHP: who serves the images. `php` (default): the generated `.htaccess`
/// hands every existing image to `imagenext.php`, which compares mtimes on
/// each request; `direct`: Apache serves current-looking variants by
/// existence, and a replaced original waits for cron or *Convert now*.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Serve {
    #[default]
    Php,
    Direct,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Webp {
    /// `cwebp -q` for JPEG, and for PNG when `lossless_png` is off. GIF is always lossless.
    pub quality: f32,
    /// PNG as `cwebp -lossless` (the default, #13); `false` encodes it lossy with `quality`.
    pub lossless_png: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Avif {
    pub preset: AvifPreset,
    /// `avifenc -q`.
    pub quality: u32,
    /// Encoder threads per image; 0 = the preset's default. Not part of the
    /// conversion hash.
    pub threads: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Log {
    pub level: LogLevel,
    pub format: LogFormat,
    /// `None`: the form's default destination.
    pub file: Option<PathBuf>,
    pub max_size_mb: u64,
    pub keep: u32,
}

/// `inventory` of imagenext-watch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inventory {
    /// `"4h"`: every this long (and once at start).
    Interval(Seconds),
    /// A five-field cron expression in local time (`"0 3 * * *"`), or one of
    /// `@hourly`, `@daily`, `@weekly`, `@monthly`, `@yearly` / `@annually`,
    /// `@midnight`. Validated for shape only; the watcher evaluates it.
    Cron(String),
}

impl Inventory {
    pub fn parse(text: &str) -> std::result::Result<Inventory, String> {
        let s = text.trim();
        if let Some(name) = s.strip_prefix('@') {
            return match name {
                "hourly" | "daily" | "weekly" | "monthly" | "yearly" | "annually" | "midnight" => {
                    Ok(Inventory::Cron(s.to_string()))
                }
                _ => Err(format!(
                    "inventory {text:?}: unknown schedule (@hourly, @daily, @weekly, @monthly, @yearly)"
                )),
            };
        }
        let fields: Vec<&str> = s.split_whitespace().collect();
        if fields.len() > 1 {
            if fields.len() != 5 {
                return Err(format!(
                    "inventory {text:?}: a cron expression has five fields (minute hour day month weekday)"
                ));
            }
            for f in &fields {
                if !f
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '*' | ',' | '-' | '/'))
                {
                    return Err(format!("inventory {text:?}: unexpected characters in {f:?}"));
                }
            }
            return Ok(Inventory::Cron(fields.join(" ")));
        }
        match crate::duration::parse(s) {
            Ok(d) if d.0 > 0 => Ok(Inventory::Interval(d)),
            Ok(_) => Err(format!("inventory {text:?}: an interval must be longer than 0")),
            Err(e) => Err(format!(
                "inventory: {e}; or a cron expression such as \"0 3 * * *\", or @daily"
            )),
        }
    }
}

impl std::fmt::Display for Inventory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Inventory::Interval(d) => write!(f, "{d}"),
            Inventory::Cron(c) => f.write_str(c),
        }
    }
}

impl Serialize for Inventory {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Inventory {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        // A bare number is seconds, like every duration.
        let v = toml::Value::deserialize(d)?;
        let text = match v {
            toml::Value::String(s) => s,
            toml::Value::Integer(i) if i >= 0 => i.to_string(),
            other => {
                return Err(serde::de::Error::custom(format!(
                    "inventory must be a string such as \"0 3 * * *\" or \"4h\", got {other}"
                )))
            }
        };
        Inventory::parse(&text).map_err(serde::de::Error::custom)
    }
}

/// imagenext-watch's own settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchSettings {
    pub inventory: Inventory,
    /// Convert a changed image once it has stopped changing this long.
    pub settle: Seconds,
}

/// Where imagenext-server listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listen {
    /// `host:port` (`127.0.0.1:8090`, `[::1]:8090`).
    Tcp(String),
    /// `unix:/run/imagenext/imagenext.sock`
    Unix(PathBuf),
}

impl Listen {
    pub fn parse(text: &str) -> std::result::Result<Listen, String> {
        let s = text.trim();
        if let Some(p) = s.strip_prefix("unix:") {
            if !Path::new(p).is_absolute() {
                return Err(format!("listen {text:?}: a unix socket needs an absolute path"));
            }
            return Ok(Listen::Unix(PathBuf::from(p)));
        }
        let (host, port) = s
            .rsplit_once(':')
            .ok_or_else(|| format!("listen {text:?}: use host:port (127.0.0.1:8090) or unix:/path"))?;
        if host.is_empty() || port.parse::<u16>().is_err() {
            return Err(format!("listen {text:?}: use host:port (127.0.0.1:8090) or unix:/path"));
        }
        Ok(Listen::Tcp(s.to_string()))
    }
}

impl std::fmt::Display for Listen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Listen::Tcp(s) => f.write_str(s),
            Listen::Unix(p) => write!(f, "unix:{}", p.display()),
        }
    }
}

/// The origin of proxy mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// As written, without a trailing `/`: `https://origin.example.com`.
    pub url: String,
    pub https: bool,
    pub host: String,
    pub port: Option<u16>,
    /// The path prefix (`""` or `/base`).
    pub path: String,
}

impl Origin {
    pub fn parse(text: &str) -> std::result::Result<Origin, String> {
        let s = text.trim().trim_end_matches('/');
        let bad = || format!("origin {text:?}: use http://host[:port][/path] or https://…");
        let (https, rest) = if let Some(r) = s.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = s.strip_prefix("http://") {
            (false, r)
        } else {
            return Err(bad());
        };
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        if authority.is_empty() || authority.contains('@') || path.contains(['?', '#']) {
            return Err(bad());
        }
        let (host, port) = if authority.starts_with('[') {
            // [::1]:8080
            let end = authority.find(']').ok_or_else(bad)?;
            let host = &authority[..=end];
            let port = authority[end + 1..].strip_prefix(':');
            (host.to_string(), port)
        } else {
            match authority.rsplit_once(':') {
                Some((h, p)) => (h.to_string(), Some(p)),
                None => (authority.to_string(), None),
            }
        };
        let port = match port {
            Some(p) => Some(p.parse::<u16>().map_err(|_| bad())?),
            None => None,
        };
        if host.is_empty() {
            return Err(bad());
        }
        Ok(Origin {
            url: s.to_string(),
            https,
            host: host.to_ascii_lowercase(),
            port,
            path: path.to_string(),
        })
    }
}

/// imagenext-server's own settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSettings {
    pub listen: Listen,
    /// `Some` in proxy mode.
    pub origin: Option<Origin>,
    /// Proxy mode: `Host` sent to the origin (default: the origin's host).
    pub origin_host: String,
    pub origin_timeout: Seconds,
    pub error_cache: Seconds,
    pub revalidate: Seconds,
}

/// PHP's own settings (read by `imagenext.php`; kept in `effective.toml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhpSettings {
    /// Lower-case hex.
    pub admin_token_sha256: String,
    pub background: Background,
    pub serve: Serve,
}

/// Which defaults were used for the directories (not part of the settings:
/// two configurations that differ only here compare equal).
#[derive(Debug, Clone, Copy, Default)]
pub struct Defaulted {
    pub cache_dir: bool,
    pub state_dir: bool,
}

impl PartialEq for Defaulted {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// The settings in effect, every default filled in.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub form: Form,
    /// The site name (`var-www-html`; in proxy mode the origin's host).
    pub site: String,
    pub root: PathBuf,
    pub cache_dir: PathBuf,
    pub state_dir: PathBuf,

    pub policy: Policy,
    pub min_saving: f64,
    pub extensions: Vec<String>,
    pub exclude: Vec<String>,
    pub icc: IccPolicy,
    pub webp: Webp,
    pub avif: Avif,

    pub max_pixels: u64,
    pub max_frames: u32,
    /// Originals at or below this size are served as they are (`Size(0)`: no lower limit).
    pub min_size: Size,
    /// Larger originals are not converted (`Size(0)`: no upper limit).
    pub max_size: Size,
    pub compare_inode: bool,

    pub records: Records,
    pub records_map_size_mb: usize,
    pub records_max_readers: u32,

    pub short_cache: Option<Seconds>,
    pub long_cache: Option<Seconds>,

    pub jobs: usize,
    /// `Size(0)`: no check.
    pub min_free: Size,
    pub debug_header: bool,

    pub group: Option<String>,
    pub file_mode: Mode,
    pub dir_mode: Mode,

    pub log: Log,

    /// `Some` for [`Form::Watch`] only.
    pub watch: Option<WatchSettings>,
    /// `Some` for the server forms only.
    pub server: Option<ServerSettings>,
    /// `Some` for [`Form::Php`] only.
    pub php: Option<PhpSettings>,

    pub defaulted: Defaulted,
}

// ---------------------------------------------------------------------------
// Input: what a file, a set of directives or a PHP array says.

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct InputWebp {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lossless_png: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct InputAvif {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<AvifPreset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct InputLog {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<LogLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<LogFormat>,
    /// `""`: the form's default destination.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_size_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep: Option<u32>,
}

macro_rules! input_struct {
    ($( $(#[$m:meta])* $name:ident : $ty:ty ),* $(,)?) => {
        /// The settings as written: every key optional. Fill it from TOML
        /// ([`Input::from_toml`]) or key by key ([`Input::set`]), then resolve it
        /// with [`Config::from_input`].
        #[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
        #[serde(deny_unknown_fields)]
        pub struct Input {
            $( $(#[$m])* #[serde(default, skip_serializing_if = "Option::is_none")] pub $name: Option<$ty>, )*
        }
    };
}

input_struct! {
    /// Only in `effective.toml`: the form it was written for.
    form: String,
    root: PathBuf,
    cache_dir: PathBuf,
    state_dir: PathBuf,
    policy: Policy,
    min_saving: f64,
    extensions: Vec<String>,
    exclude: Vec<String>,
    icc: IccPolicy,
    max_pixels: u64,
    max_frames: u32,
    min_size: Size,
    max_size: Size,
    compare_inode: bool,
    records: Records,
    records_map_size_mb: usize,
    records_max_readers: u32,
    short_cache: Seconds,
    long_cache: Seconds,
    jobs: usize,
    min_free: Size,
    debug_header: bool,
    group: String,
    file_mode: Mode,
    dir_mode: Mode,
    inventory: Inventory,
    settle: Seconds,
    listen: String,
    origin: String,
    origin_host: String,
    origin_timeout: Seconds,
    error_cache: Seconds,
    revalidate: Seconds,
    admin_token_sha256: String,
    background: Background,
    serve: Serve,
    // Tables last: TOML wants plain values before tables.
    webp: InputWebp,
    avif: InputAvif,
    log: InputLog,
}

/// The type of a setting's value, for [`Input::set`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Path,
    Bool,
    Int,
    Float,
    List,
    Duration,
    Size,
    Mode,
}

/// Who reads a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Every,
    Watch,
    Server,
    /// The server in proxy mode.
    Proxy,
    Php,
}

/// Every setting: its key (`webp.quality` for grouped ones), its type and
/// which form reads it. The Apache directive is `ImageNext` + the CamelCase
/// of the key ([`directive_name`]).
pub const KEYS: &[(&str, Kind, Owner)] = &[
    ("root", Kind::Path, Owner::Every),
    ("cache_dir", Kind::Path, Owner::Every),
    ("state_dir", Kind::Path, Owner::Every),
    ("policy", Kind::Text, Owner::Every),
    ("min_saving", Kind::Float, Owner::Every),
    ("extensions", Kind::List, Owner::Every),
    ("exclude", Kind::List, Owner::Every),
    ("icc", Kind::Text, Owner::Every),
    ("webp.quality", Kind::Float, Owner::Every),
    ("webp.lossless_png", Kind::Bool, Owner::Every),
    ("avif.preset", Kind::Text, Owner::Every),
    ("avif.quality", Kind::Int, Owner::Every),
    ("avif.threads", Kind::Int, Owner::Every),
    ("max_pixels", Kind::Int, Owner::Every),
    ("max_frames", Kind::Int, Owner::Every),
    ("min_size", Kind::Size, Owner::Every),
    ("max_size", Kind::Size, Owner::Every),
    ("compare_inode", Kind::Bool, Owner::Every),
    ("records", Kind::Text, Owner::Every),
    ("records_map_size_mb", Kind::Int, Owner::Every),
    ("records_max_readers", Kind::Int, Owner::Every),
    ("short_cache", Kind::Duration, Owner::Every),
    ("long_cache", Kind::Duration, Owner::Every),
    ("jobs", Kind::Int, Owner::Every),
    ("min_free", Kind::Size, Owner::Every),
    ("debug_header", Kind::Bool, Owner::Every),
    ("group", Kind::Text, Owner::Every),
    ("file_mode", Kind::Mode, Owner::Every),
    ("dir_mode", Kind::Mode, Owner::Every),
    ("log.level", Kind::Text, Owner::Every),
    ("log.format", Kind::Text, Owner::Every),
    ("log.file", Kind::Path, Owner::Every),
    ("log.max_size_mb", Kind::Int, Owner::Every),
    ("log.keep", Kind::Int, Owner::Every),
    ("inventory", Kind::Text, Owner::Watch),
    ("settle", Kind::Duration, Owner::Watch),
    ("listen", Kind::Text, Owner::Server),
    ("origin", Kind::Text, Owner::Server),
    ("origin_host", Kind::Text, Owner::Proxy),
    ("origin_timeout", Kind::Duration, Owner::Proxy),
    ("error_cache", Kind::Duration, Owner::Proxy),
    ("revalidate", Kind::Duration, Owner::Proxy),
    ("admin_token_sha256", Kind::Text, Owner::Php),
    ("background", Kind::Text, Owner::Php),
    ("serve", Kind::Text, Owner::Php),
];

/// The settings Apache accepts only in the server and virtual host configuration, not in
/// `<Directory>` or `.htaccess`: paths, permissions, and what the server's administrator sizes for
/// the machine (threads, memory, disk, records, logging). Whoever may write `.htaccess` keeps the
/// site's conversion choices (`policy`, qualities, `exclude`, `min_size`, caching headers, …).
pub fn server_config_only(key: &str) -> bool {
    matches!(
        key,
        "root"
            | "cache_dir"
            | "state_dir"
            | "group"
            | "file_mode"
            | "dir_mode"
            | "jobs"
            | "avif.threads"
            | "max_pixels"
            | "max_frames"
            | "max_size"
            | "min_free"
            | "records"
            | "records_map_size_mb"
            | "records_max_readers"
            | "compare_inode"
    ) || key.starts_with("log.")
}

/// `webp.quality` -> `ImageNextWebpQuality`.
pub fn directive_name(key: &str) -> String {
    let mut s = String::from("ImageNext");
    for word in key.split(['.', '_']) {
        let mut c = word.chars();
        if let Some(first) = c.next() {
            s.push(first.to_ascii_uppercase());
            s.extend(c);
        }
    }
    s
}

/// `ImageNextWebpQuality` (any case) -> `webp.quality`. `None` for an unknown
/// directive (and for `ImageNext` itself, the On/Off switch).
pub fn key_for_directive(directive: &str) -> Option<&'static str> {
    KEYS.iter()
        .map(|(k, _, _)| *k)
        .find(|k| directive_name(k).eq_ignore_ascii_case(directive))
}

pub fn kind_of(key: &str) -> Option<Kind> {
    KEYS.iter().find(|(k, _, _)| *k == key).map(|(_, kind, _)| *kind)
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => Some(true),
        "off" | "false" | "no" | "0" => Some(false),
        _ => None,
    }
}

impl Input {
    /// Parses a TOML document (unknown keys are errors).
    pub fn from_toml(text: &str) -> Result<Input> {
        toml::from_str(text).map_err(|e| Error::Config(e.to_string().trim_end().to_string()))
    }

    /// Sets one setting from its text, as the modules read directives:
    /// `set("webp.quality", "80")`, `set("exclude", "raw/** tmp/**")`,
    /// `set("debug_header", "on")`. Lists are split on whitespace.
    pub fn set(&mut self, key: &str, value: &str) -> Result<()> {
        let kind = kind_of(key).ok_or_else(|| Error::Config(format!("unknown setting {key:?}")))?;
        let bad = |what: &str| Error::Config(format!("{key}: {value:?} is not {what}"));
        let v = match kind {
            Kind::Text | Kind::Path | Kind::Duration | Kind::Size | Kind::Mode => {
                toml::Value::String(value.trim().to_string())
            }
            Kind::Bool => toml::Value::Boolean(parse_bool(value).ok_or_else(|| bad("on or off"))?),
            Kind::Int => toml::Value::Integer(value.trim().parse().map_err(|_| bad("a whole number"))?),
            Kind::Float => toml::Value::Float(value.trim().parse().map_err(|_| bad("a number"))?),
            Kind::List => toml::Value::Array(
                value
                    .split_whitespace()
                    .map(|s| toml::Value::String(s.to_string()))
                    .collect(),
            ),
        };
        self.set_value(key, v)
    }

    /// Sets one setting from a TOML value (PHP arrays converted by the caller).
    pub fn set_value(&mut self, key: &str, value: toml::Value) -> Result<()> {
        if kind_of(key).is_none() {
            return Err(Error::Config(format!("unknown setting {key:?}")));
        }
        let mut table = toml::Table::try_from(&*self).map_err(|e| Error::Config(e.to_string()))?;
        match key.split_once('.') {
            Some((group, sub)) => {
                let entry = table
                    .entry(group.to_string())
                    .or_insert_with(|| toml::Value::Table(Default::default()));
                if let toml::Value::Table(t) = entry {
                    t.insert(sub.to_string(), value);
                }
            }
            None => {
                table.insert(key.to_string(), value);
            }
        }
        *self = toml::Value::Table(table)
            .try_into()
            .map_err(|e: toml::de::Error| Error::Config(format!("{key}: {}", e.message())))?;
        Ok(())
    }

    /// The keys that are set, dotted (`webp.quality`), for form checks.
    pub fn keys(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Ok(t) = toml::Table::try_from(self) {
            for (k, v) in t {
                match v {
                    toml::Value::Table(sub) => out.extend(sub.keys().map(|s| format!("{k}.{s}"))),
                    _ => out.push(k),
                }
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Resolution

/// How [`locate`] found the configuration file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// `--config`
    Option,
    /// `IMAGENEXT_CONFIG`
    Environment,
    /// The default path of the system.
    Default,
}

/// Where watch, batch and the server read their file: `--config`, then
/// `IMAGENEXT_CONFIG`, then `<config_dir>/<form>.toml`. Returns the path and how
/// it was chosen; the file may not exist (the caller reports it, or the
/// batch falls back to `--root`).
pub fn locate(form: Form, option: Option<&Path>, platform: &Platform) -> (PathBuf, Found) {
    if let Some(p) = option {
        return (p.to_path_buf(), Found::Option);
    }
    if let Some(p) = std::env::var_os("IMAGENEXT_CONFIG").filter(|v| !v.is_empty()) {
        return (PathBuf::from(p), Found::Environment);
    }
    let name = form.config_file_name().unwrap_or("imagenext.toml");
    (platform.config_dir.join(name), Found::Default)
}

/// Removes `.` and resolves `..` lexically.
pub fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn absolute(p: &Path, base: &Path) -> PathBuf {
    if p.is_absolute() {
        normalize(p)
    } else {
        normalize(&base.join(p))
    }
}

fn config_err(m: impl Into<String>) -> Error {
    Error::Config(m.into())
}

/// As root, a settings file decides which directories root creates and hands over (`prepare`, a
/// batch run as root): one that another user can write would let that user choose them
/// (`state_dir = "/etc"`). Like sshd's StrictModes, root refuses a file, or a directory holding it,
/// that is not owned by root or that a group or others may write (a sticky directory may be shared).
fn refuse_untrusted_as_root(path: &Path) -> Result<()> {
    #[cfg(unix)]
    if crate::perms::is_root() {
        use std::os::unix::fs::MetadataExt;
        let file = std::fs::metadata(path).map_err(|e| Error::io(path, e))?;
        let mut why = untrusted(file.uid(), file.mode(), false).map(|w| format!("{}: {w}", path.display()));
        if why.is_none() {
            let dir = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            if let Ok(d) = std::fs::metadata(dir) {
                why = untrusted(d.uid(), d.mode(), true).map(|w| format!("{} (its directory): {w}", dir.display()));
            }
        }
        if let Some(why) = why {
            return Err(Error::Config(format!(
                "{why}; root does not read settings another user can change. Run it as the user that converts \
                 (sudo -u <web server user> …), or make the file root's and not writable by others"
            )));
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Why a file or directory with this owner and mode is not trusted by root, if it is not.
#[cfg_attr(not(unix), allow(dead_code))]
fn untrusted(uid: u32, mode: u32, dir: bool) -> Option<String> {
    if uid != 0 {
        return Some(format!("owned by uid {uid}, not root"));
    }
    let sticky = dir && mode & 0o1000 != 0;
    if mode & 0o022 != 0 && !sticky {
        return Some(format!("writable by its group or others (mode {:04o})", mode & 0o7777));
    }
    None
}

impl Config {
    /// Reads `path` for `form` on this system. Relative paths are resolved
    /// against the file's directory. See [`Config::from_input`] for the rules.
    pub fn load(form: Form, path: &Path) -> Result<Config> {
        Config::load_with(form, path, &Platform::current())
    }

    pub fn load_with(form: Form, path: &Path, platform: &Platform) -> Result<Config> {
        refuse_untrusted_as_root(path)?;
        let text = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
        let base = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let base = absolute(&base, &std::env::current_dir().unwrap_or_default());
        Config::parse(form, &text, &base, platform).map_err(|e| match e {
            Error::Config(m) => Error::Config(format!("{}: {m}", path.display())),
            other => other,
        })
    }

    /// Parses a TOML document; relative paths are resolved against `base`.
    pub fn parse(form: Form, text: &str, base: &Path, platform: &Platform) -> Result<Config> {
        Config::from_input(form, Input::from_toml(text)?, base, platform)
    }

    /// `imagenext-batch --root <dir> [--cache <dir>] [--state <dir>]`: no file,
    /// every other setting at its default. Relative paths are resolved
    /// against the current directory.
    pub fn from_root(root: &Path, cache: Option<&Path>, state: Option<&Path>) -> Result<Config> {
        let cwd = std::env::current_dir().map_err(|e| Error::io(".", e))?;
        Config::from_root_with(root, cache, state, &cwd, &Platform::current())
    }

    pub fn from_root_with(
        root: &Path,
        cache: Option<&Path>,
        state: Option<&Path>,
        cwd: &Path,
        platform: &Platform,
    ) -> Result<Config> {
        let input = Input {
            root: Some(root.to_path_buf()),
            cache_dir: cache.map(Path::to_path_buf),
            state_dir: state.map(Path::to_path_buf),
            ..Input::default()
        };
        Config::from_input(Form::Batch, input, cwd, platform)
    }

    /// Resolves the settings of `form` (the program reading them): checks the
    /// keys belong to that form, fills in every default and validates.
    ///
    /// * `input.form` (only written in `effective.toml`) names the form the
    ///   settings were written for. [`Form::Batch`] accepts any form's file
    ///   (`imagenext-batch run --config <state_dir>/effective.toml`); other forms
    ///   accept only their own.
    /// * The server forms: `origin` decides local or proxy mode.
    /// * `base` resolves relative paths (the file's directory; for PHP, the
    ///   `imagenext/` directory, whose parent is the default root).
    pub fn from_input(form: Form, input: Input, base: &Path, platform: &Platform) -> Result<Config> {
        let mut form = match &input.form {
            None => form,
            Some(name) => {
                let named = Form::from_name(name)
                    .ok_or_else(|| config_err(format!("form {name:?} is not a form of image/next")))?;
                if form != Form::Batch && named.name() != form.name() {
                    return Err(config_err(format!(
                        "this file was written for {} (form = {name:?}); {} cannot read it",
                        named.name(),
                        form.name()
                    )));
                }
                named
            }
        };
        if form.is_server() {
            form = if input.origin.is_some() {
                Form::ServerProxy
            } else {
                Form::ServerLocal
            };
        }

        // Keys of another form are errors.
        for key in input.keys() {
            if key == "form" {
                continue;
            }
            let owner = KEYS.iter().find(|(k, _, _)| *k == key).map(|(_, _, o)| *o);
            let ok = match owner {
                None | Some(Owner::Every) => true,
                Some(Owner::Watch) => form == Form::Watch,
                Some(Owner::Server) => form.is_server(),
                Some(Owner::Proxy) => form == Form::ServerProxy,
                Some(Owner::Php) => form == Form::Php,
            };
            if !ok {
                let hint = match owner {
                    Some(Owner::Watch) => "a setting of imagenext-watch".to_string(),
                    Some(Owner::Server) => "a setting of imagenext-server".to_string(),
                    Some(Owner::Proxy) if form == Form::ServerLocal => {
                        "a setting of the proxy mode; set `origin` to use it".to_string()
                    }
                    Some(Owner::Proxy) => "a setting of imagenext-server's proxy mode".to_string(),
                    Some(Owner::Php) => "a setting of imagenext-php".to_string(),
                    _ => String::new(),
                };
                return Err(config_err(format!(
                    "`{key}` is {hint}; {} does not read it (remove it)",
                    form.name()
                )));
            }
        }

        let origin = match &input.origin {
            Some(o) => Some(Origin::parse(o).map_err(config_err)?),
            None => None,
        };

        // Directories.
        let root = match (&input.root, form) {
            (Some(r), _) => absolute(r, base),
            (None, Form::ServerProxy) => {
                let o = origin.as_ref().expect("proxy mode has an origin");
                platform
                    .site_dir(&site_name_for_origin(&o.host, o.port))
                    .join("originals")
            }
            (None, Form::Php) => normalize(&base.join("..")),
            (None, _) => {
                return Err(config_err(match form {
                    Form::Batch => "`root` is required (or run with --root <dir>)",
                    Form::ApacheModule => "no root: the virtual host has no DocumentRoot",
                    Form::NginxModule => "no root: set `root` in the server block",
                    _ => "`root` is required",
                }))
            }
        };
        let site = match &origin {
            Some(o) if form == Form::ServerProxy => site_name_for_origin(&o.host, o.port),
            _ => site_name(&root),
        };
        let site_dir = platform.site_dir(&site);
        let defaulted = Defaulted {
            cache_dir: input.cache_dir.is_none(),
            state_dir: input.state_dir.is_none(),
        };
        let cache_dir = match &input.cache_dir {
            Some(c) => absolute(c, base),
            None => match form {
                Form::Watch | Form::Batch => root.join("imagenext"),
                Form::Php => base.join("cache"),
                _ => site_dir.join("cache"),
            },
        };
        let state_dir = match &input.state_dir {
            Some(s) => absolute(s, base),
            None => match form {
                Form::Php => base.join(".state"),
                _ => site_dir.join("state"),
            },
        };

        let webp = input.webp.clone().unwrap_or_default();
        let avif = input.avif.clone().unwrap_or_default();
        let log = input.log.clone().unwrap_or_default();

        let watch = (form == Form::Watch).then(|| WatchSettings {
            inventory: input.inventory.clone().unwrap_or_else(|| {
                if platform.os == Os::FreeBsd {
                    Inventory::Interval(Seconds(3600))
                } else {
                    Inventory::Cron("0 3 * * *".into())
                }
            }),
            settle: input.settle.unwrap_or(Seconds(2)),
        });
        let server = if form.is_server() {
            Some(ServerSettings {
                listen: Listen::parse(input.listen.as_deref().unwrap_or("127.0.0.1:8090")).map_err(config_err)?,
                origin_host: input
                    .origin_host
                    .clone()
                    .or_else(|| {
                        origin.as_ref().map(|o| match o.port {
                            Some(p) => format!("{}:{p}", o.host),
                            None => o.host.clone(),
                        })
                    })
                    .unwrap_or_default(),
                origin,
                origin_timeout: input.origin_timeout.unwrap_or(Seconds(10)),
                error_cache: input.error_cache.unwrap_or(Seconds(10)),
                revalidate: input.revalidate.unwrap_or(Seconds(3600)),
            })
        } else {
            None
        };
        let php = if form == Form::Php {
            // imagenext.php checks the token in config.php and leaves it out of effective.toml (the hash signs the
            // admin cookie; the converter never needs it). Older versions wrote it: still checked when present.
            let token = input
                .admin_token_sha256
                .clone()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !token.is_empty() && (token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit())) {
                return Err(config_err(
                    "`admin_token_sha256` must be 64 hexadecimal characters (a SHA-256)",
                ));
            }
            Some(PhpSettings {
                admin_token_sha256: token,
                background: input.background.unwrap_or_default(),
                serve: input.serve.unwrap_or_default(),
            })
        } else {
            None
        };

        let c = Config {
            form,
            site,
            root,
            cache_dir,
            state_dir,
            policy: input.policy.unwrap_or_default(),
            min_saving: input.min_saving.unwrap_or(0.05),
            extensions: input
                .extensions
                .clone()
                .unwrap_or_else(|| ["jpg", "jpeg", "png", "gif"].map(String::from).to_vec()),
            exclude: input.exclude.clone().unwrap_or_default(),
            icc: input.icc.unwrap_or_default(),
            webp: Webp {
                quality: webp.quality.unwrap_or(80.0),
                lossless_png: webp.lossless_png.unwrap_or(true),
            },
            avif: Avif {
                preset: avif.preset.unwrap_or_default(),
                quality: avif.quality.unwrap_or(60),
                threads: avif.threads.unwrap_or(0),
            },
            max_pixels: input.max_pixels.unwrap_or(50_000_000),
            max_frames: input.max_frames.unwrap_or(10_000),
            min_size: input.min_size.unwrap_or(Size(5 * 1024)),
            max_size: input.max_size.unwrap_or(Size(10 * 1024 * 1024)),
            compare_inode: input.compare_inode.unwrap_or(false),
            records: input.records.unwrap_or_default(),
            records_map_size_mb: input.records_map_size_mb.unwrap_or(if platform.os == Os::Windows {
                64
            } else {
                1024
            }),
            records_max_readers: input.records_max_readers.unwrap_or(1022),
            short_cache: input.short_cache,
            long_cache: input.long_cache,
            jobs: input.jobs.unwrap_or(1),
            min_free: input.min_free.unwrap_or(Size(1024 * 1024 * 1024)),
            debug_header: input.debug_header.unwrap_or(false),
            group: input.group.clone(),
            file_mode: input.file_mode.unwrap_or(Mode(0o644)),
            dir_mode: input.dir_mode.unwrap_or(Mode(0o755)),
            log: Log {
                level: log.level.unwrap_or_default(),
                format: log.format.unwrap_or_default(),
                file: log
                    .file
                    .filter(|f| !f.is_empty())
                    .map(|f| absolute(Path::new(&f), base)),
                max_size_mb: log.max_size_mb.unwrap_or(10),
                keep: log.keep.unwrap_or(5),
            },
            watch,
            server,
            php,
            defaulted,
        };
        c.validate(platform)?;
        Ok(c)
    }

    /// Checks values that do not need the file system.
    pub fn validate(&self, platform: &Platform) -> Result<()> {
        if !(0.0..1.0).contains(&self.min_saving) {
            return Err(config_err(format!(
                "min_saving must be in [0, 1), got {}",
                self.min_saving
            )));
        }
        if !(0.0..=100.0).contains(&self.webp.quality) {
            return Err(config_err(format!(
                "webp.quality must be 0..=100, got {}",
                self.webp.quality
            )));
        }
        if self.avif.quality > 100 {
            return Err(config_err(format!(
                "avif.quality must be 0..=100, got {}",
                self.avif.quality
            )));
        }
        if self.avif.threads > 256 {
            return Err(config_err("avif.threads must be at most 256 (0 = preset default)"));
        }
        if self.extensions.is_empty() {
            return Err(config_err("extensions is empty"));
        }
        for ext in &self.extensions {
            let e = ext.to_ascii_lowercase();
            if !["jpg", "jpeg", "jpe", "jfif", "png", "gif"].contains(&e.as_str()) {
                return Err(config_err(format!(
                    "extensions: {ext} is not a supported input (jpg, jpeg, jpe, jfif, png, gif)"
                )));
            }
        }
        for g in &self.exclude {
            globset::Glob::new(g).map_err(|e| config_err(format!("exclude {g:?}: {e}")))?;
        }
        if self.compare_inode && platform.os == Os::Windows {
            return Err(config_err("compare_inode is not supported on Windows"));
        }
        if self.max_pixels == 0 || self.max_frames == 0 {
            return Err(config_err("max_pixels and max_frames must be positive"));
        }
        if self.max_size.0 != 0 && self.min_size >= self.max_size {
            return Err(config_err(format!(
                "min_size ({}) must be below max_size ({})",
                self.min_size, self.max_size
            )));
        }
        if self.jobs == 0 {
            return Err(config_err("jobs must be at least 1"));
        }
        if self.records_max_readers == 0 || self.records_map_size_mb == 0 {
            return Err(config_err(
                "records_max_readers and records_map_size_mb must be positive",
            ));
        }
        if self.log.max_size_mb == 0 {
            return Err(config_err("log.max_size_mb must be at least 1"));
        }
        if self.file_mode.0 & 0o600 != 0o600 {
            return Err(config_err(format!(
                "file_mode {} must let the owner read and write (0600 at least)",
                self.file_mode
            )));
        }
        if self.dir_mode.0 & 0o700 != 0o700 {
            return Err(config_err(format!(
                "dir_mode {} must give the owner rwx (0700 at least)",
                self.dir_mode
            )));
        }
        if self.group.as_deref().is_some_and(|g| g.trim().is_empty()) {
            return Err(config_err("group is empty (remove it to inherit)"));
        }
        let (root, cache, state) = (&self.root, &self.cache_dir, &self.state_dir);
        if !root.is_absolute() || !cache.is_absolute() || !state.is_absolute() {
            return Err(config_err("root, cache_dir and state_dir must be absolute paths"));
        }
        if cache == root || root.starts_with(cache) {
            return Err(config_err(format!(
                "cache_dir ({}) must not be root or one of its parents",
                cache.display()
            )));
        }
        if state == root || root.starts_with(state) {
            return Err(config_err(format!(
                "state_dir ({}) must not be root or one of its parents",
                state.display()
            )));
        }
        if state == cache || state.starts_with(cache) || cache.starts_with(state) {
            return Err(config_err(format!(
                "state_dir ({}) and cache_dir ({}) must be separate directories, neither inside the other",
                state.display(),
                cache.display()
            )));
        }
        Ok(())
    }

    /// Hash of the settings that change conversion results (policy,
    /// min_saving, extensions, icc, webp, avif except threads, and the
    /// limits). Stored in `<state_dir>/settings`.
    pub fn conversion_hash(&self) -> String {
        #[derive(Serialize)]
        struct Relevant<'a> {
            policy: Policy,
            min_saving: f64,
            extensions: &'a [String],
            icc: IccPolicy,
            webp_quality: f32,
            webp_lossless_png: bool,
            avif_preset: AvifPreset,
            avif_quality: u32,
            max_pixels: u64,
            max_frames: u32,
            min_size: u64,
            max_size: u64,
            compare_inode: bool,
            /// `smallest` keeps the WebP and the AVIF only when it is smaller:
            /// caches built when it kept both, or only the lighter one, are
            /// rebuilt. Absent for the other policies, so their hash did not
            /// change.
            #[serde(skip_serializing_if = "Option::is_none")]
            smallest: Option<&'static str>,
        }
        let json = serde_json::to_vec(&Relevant {
            policy: self.policy,
            min_saving: self.min_saving,
            extensions: &self.extensions,
            icc: self.icc,
            webp_quality: self.webp.quality,
            webp_lossless_png: self.webp.lossless_png,
            avif_preset: self.avif.preset,
            avif_quality: self.avif.quality,
            max_pixels: self.max_pixels,
            max_frames: self.max_frames,
            min_size: self.min_size.0,
            max_size: self.max_size.0,
            compare_inode: self.compare_inode,
            smallest: (self.policy == Policy::Smallest).then_some("webp, avif if smaller"),
        })
        .expect("config serializes");
        Sha1::digest(&json).iter().take(8).map(|b| format!("{b:02x}")).collect()
    }

    /// True when `ext` (without the dot) is a configured input extension.
    pub fn is_image_extension(&self, ext: &str) -> bool {
        self.extensions.iter().any(|e| e.eq_ignore_ascii_case(ext))
    }

    /// `cache_dir` relative to the root, when it is inside it.
    pub fn cache_within_root(&self) -> Option<PathBuf> {
        self.cache_dir.strip_prefix(&self.root).ok().map(Path::to_path_buf)
    }

    /// `state_dir` relative to the root, when it is inside it (PHP).
    pub fn state_within_root(&self) -> Option<PathBuf> {
        self.state_dir.strip_prefix(&self.root).ok().map(Path::to_path_buf)
    }

    /// The formats the policy produces, in preference order for ties.
    pub fn wanted_formats(&self) -> &'static [crate::Format] {
        use crate::Format::{Avif, Webp};
        match self.policy {
            Policy::Webp => &[Webp],
            Policy::Avif => &[Avif],
            Policy::Smallest => &[Avif, Webp],
        }
    }

    /// The `Cache-Control` value for a response, or `None` (send no header).
    pub fn cache_control(&self, class: CacheClass) -> Option<String> {
        let d = match class {
            CacheClass::Short => self.short_cache,
            CacheClass::Long => self.long_cache,
        }?;
        Some(format!("public, max-age={}", d.0))
    }

    /// Records are used (`records = "auto"`).
    pub fn uses_records(&self) -> bool {
        self.records == Records::Auto
    }
}

/// Which of the two durations a response gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheClass {
    Short,
    Long,
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn root_trusts_only_settings_root_owns_and_others_cannot_write() {
        assert_eq!(untrusted(0, 0o100644, false), None);
        assert_eq!(untrusted(0, 0o100600, false), None);
        assert!(untrusted(33, 0o100644, false).unwrap().contains("uid 33"));
        assert!(untrusted(0, 0o100664, false).unwrap().contains("0664"));
        assert!(untrusted(0, 0o100646, false).unwrap().contains("0646"));
        assert_eq!(untrusted(0, 0o40755, true), None);
        assert!(untrusted(0, 0o40775, true).is_some());
        assert_eq!(
            untrusted(0, 0o41777, true),
            None,
            "sticky (/tmp): others cannot replace root's file"
        );
        assert!(
            untrusted(0, 0o101666, false).is_some(),
            "sticky means nothing on a file"
        );
    }

    fn linux() -> Platform {
        Platform::for_os(Os::Linux)
    }

    fn parse(form: Form, text: &str) -> Result<Config> {
        Config::parse(form, text, Path::new("/etc/imagenext"), &linux())
    }

    const MIN: &str = "root = \"/var/www/html\"\n";

    #[test]
    fn defaults_per_form() {
        let b = parse(Form::Batch, MIN).unwrap();
        assert_eq!(b.site, "var-www-html");
        assert_eq!(b.cache_dir, Path::new("/var/www/html/imagenext"));
        assert_eq!(b.state_dir, Path::new("/var/lib/imagenext/var-www-html/state"));
        assert!(b.defaulted.state_dir);
        assert_eq!(b.policy, Policy::Webp);
        assert_eq!(b.min_saving, 0.05);
        assert_eq!(b.jobs, 1);
        assert_eq!(b.min_free, Size(1 << 30));
        assert_eq!((b.file_mode, b.dir_mode), (Mode(0o644), Mode(0o755)));
        assert_eq!(b.cache_within_root(), Some(PathBuf::from("imagenext")));
        assert!(b.watch.is_none() && b.server.is_none() && b.php.is_none());

        let w = parse(Form::Watch, MIN).unwrap();
        assert_eq!(w.cache_dir, b.cache_dir);
        assert_eq!(w.state_dir, b.state_dir, "watch and batch share the site's state");
        let ws = w.watch.unwrap();
        assert_eq!(ws.inventory, Inventory::Cron("0 3 * * *".into()));
        assert_eq!(ws.settle, Seconds(2));
        let bsd = Config::parse(Form::Watch, MIN, Path::new("/"), &Platform::for_os(Os::FreeBsd)).unwrap();
        assert_eq!(bsd.watch.unwrap().inventory, Inventory::Interval(Seconds(3600)));
        assert_eq!(bsd.state_dir, Path::new("/var/db/imagenext/var-www-html/state"));

        let s = parse(Form::ServerLocal, MIN).unwrap();
        assert_eq!(s.form, Form::ServerLocal);
        assert_eq!(s.cache_dir, Path::new("/var/lib/imagenext/var-www-html/cache"));
        let ss = s.server.unwrap();
        assert_eq!(ss.listen, Listen::Tcp("127.0.0.1:8090".into()));
        assert!(ss.origin.is_none());

        let p = parse(Form::ServerLocal, "origin = \"https://Origin.example.com/\"\n").unwrap();
        assert_eq!(p.form, Form::ServerProxy);
        assert_eq!(p.site, "origin.example.com");
        assert_eq!(p.root, Path::new("/var/lib/imagenext/origin.example.com/originals"));
        assert_eq!(p.cache_dir, Path::new("/var/lib/imagenext/origin.example.com/cache"));
        let ps = p.server.unwrap();
        assert_eq!(ps.origin_host, "origin.example.com");
        assert_eq!(ps.revalidate, Seconds(3600));
        assert_eq!((ps.origin_timeout, ps.error_cache), (Seconds(10), Seconds(10)));

        for form in [Form::ApacheModule, Form::NginxModule] {
            let m = parse(form, MIN).unwrap();
            assert_eq!(m.cache_dir, Path::new("/var/lib/imagenext/var-www-html/cache"));
            assert_eq!(m.state_dir, Path::new("/var/lib/imagenext/var-www-html/state"));
        }

        let token = "a".repeat(64);
        let php = Config::parse(
            Form::Php,
            &format!("admin_token_sha256 = \"{token}\"\n"),
            Path::new("/home/u/public_html/imagenext"),
            &linux(),
        )
        .unwrap();
        assert_eq!(php.root, Path::new("/home/u/public_html"));
        assert_eq!(php.cache_dir, Path::new("/home/u/public_html/imagenext/cache"));
        assert_eq!(php.state_dir, Path::new("/home/u/public_html/imagenext/.state"));
        let p = php.php.unwrap();
        assert_eq!(p.background, Background::Auto);
        assert_eq!(p.serve, Serve::Php);
    }

    #[test]
    fn the_examples_are_valid_and_show_the_defaults() {
        for (form, text) in [
            (Form::Batch, include_str!("../../../examples/batch.toml")),
            (Form::Watch, include_str!("../../../examples/watch.toml")),
            (Form::Server, include_str!("../../../examples/server.toml")),
        ] {
            let c = parse(form, text).unwrap_or_else(|e| panic!("{form:?}: {e}"));
            let d = parse(form, "root = \"/var/www/html\"\n").unwrap();
            assert_eq!(c, d, "{form:?}: an example shows the defaults");
        }
    }

    #[test]
    fn root_is_required_where_documented() {
        for form in [Form::Watch, Form::Batch, Form::ServerLocal, Form::ApacheModule] {
            let e = parse(form, "").unwrap_err();
            assert!(e.to_string().contains("root"), "{form:?}: {e}");
            assert_eq!(e.exit_code(), 2);
        }
    }

    #[test]
    fn from_root_mode() {
        let c = Config::from_root_with(
            Path::new("html"),
            None,
            Some(Path::new("state")),
            Path::new("/srv/site"),
            &linux(),
        )
        .unwrap();
        assert_eq!(c.root, Path::new("/srv/site/html"));
        assert_eq!(c.cache_dir, Path::new("/srv/site/html/imagenext"));
        assert_eq!(c.state_dir, Path::new("/srv/site/state"));
        assert!(!c.defaulted.state_dir && c.defaulted.cache_dir);
    }

    #[test]
    fn flat_keys_and_groups() {
        let c = parse(
            Form::Batch,
            "root = \"/var/www/html\"\npolicy = \"smallest\"\nexclude = [\"private/**\"]\nshort_cache = \"5s\"\n\
             long_cache = \"1d\"\nmin_free = \"500MB\"\nfile_mode = \"0640\"\ngroup = \"www-data\"\nrecords = \"off\"\n\
             [webp]\nquality = 70\n[avif]\npreset = \"fast\"\nthreads = 2\n[log]\nlevel = \"debug\"\nformat = \"json\"\nfile = \"log/x.log\"\n",
        )
        .unwrap();
        assert_eq!(c.policy, Policy::Smallest);
        assert_eq!(c.webp.quality, 70.0);
        assert_eq!(c.avif.preset, AvifPreset::Fast);
        assert_eq!(c.avif.threads, 2);
        assert_eq!(c.cache_control(CacheClass::Short).as_deref(), Some("public, max-age=5"));
        assert_eq!(
            c.cache_control(CacheClass::Long).as_deref(),
            Some("public, max-age=86400")
        );
        assert_eq!(c.min_free, Size(500 << 20));
        assert_eq!(c.file_mode, Mode(0o640));
        assert_eq!(c.records, Records::Off);
        assert_eq!(c.log.level, LogLevel::Debug);
        assert_eq!(c.log.file.as_deref(), Some(Path::new("/etc/imagenext/log/x.log")));
        let d = parse(Form::Batch, MIN).unwrap();
        assert_eq!(d.cache_control(CacheClass::Short), None, "no header by default");
    }

    #[test]
    fn relative_paths_follow_the_file() {
        let c = Config::parse(
            Form::Batch,
            "root = \"html\"\ncache_dir = \"cache\"\nstate_dir = \"../state\"\n",
            Path::new("/srv/site"),
            &linux(),
        )
        .unwrap();
        assert_eq!(c.root, Path::new("/srv/site/html"));
        assert_eq!(c.cache_dir, Path::new("/srv/site/cache"));
        assert_eq!(c.state_dir, Path::new("/srv/state"));
        assert_eq!(c.cache_within_root(), None);
    }

    #[test]
    fn rejects_bad_values() {
        for extra in [
            "min_saving = 1.5\n",
            "policy = \"jpegxl\"\n",
            "extensions = [\"bmp\"]\n",
            "extensions = []\n",
            "exclude = [\"[\"]\n",
            "jobs = 0\n",
            "nonsense = 1\n",
            "short_cache = \"5x\"\n",
            "long_cache = -1\n",
            "records = \"maybe\"\n",
            "min_free = \"1TB\"\n",
            "min_free = 100\n",
            "file_mode = 644\n",
            "file_mode = \"0444\"\n",
            "dir_mode = \"0644\"\n",
            "group = \"\"\n",
            "[webp]\nquality = 120\n",
            "[webp]\nnope = 1\n",
            "[log]\nlevel = \"loud\"\n",
            "[source]\nroot = \"/x\"\n",
            "[cache]\ndir = \"/x\"\n",
            "cache_dir = \"/var/www\"\n",
            "cache_dir = \"/var/www/html\"\n",
            "state_dir = \"/var/www/html/imagenext/state\"\n",
            "state_dir = \"/var/www/html/imagenext\"\n",
            "state_dir = \"/\"\n",
            "form = \"cgi\"\n",
        ] {
            let text = format!("{MIN}{extra}");
            let r = parse(Form::Batch, &text);
            assert!(r.is_err(), "accepted: {extra}");
            assert_eq!(r.unwrap_err().exit_code(), 2);
        }
    }

    #[test]
    fn keys_of_another_form_are_errors() {
        let e = parse(Form::Batch, "root = \"/r\"\ninventory = \"@daily\"\n").unwrap_err();
        assert!(e.to_string().contains("imagenext-watch"), "{e}");
        assert!(parse(Form::Watch, "root = \"/r\"\ninventory = \"@daily\"\n").is_ok());
        assert!(parse(Form::Watch, "root = \"/r\"\nlisten = \"127.0.0.1:1\"\n").is_err());
        assert!(parse(Form::ServerLocal, "root = \"/r\"\nrevalidate = \"1h\"\n")
            .unwrap_err()
            .to_string()
            .contains("origin"));
        assert!(parse(Form::ServerLocal, "origin = \"http://o\"\nrevalidate = \"2h\"\n").is_ok());
        assert!(parse(Form::Batch, "root = \"/r\"\nbackground = \"off\"\n").is_err());
        assert!(parse(Form::Batch, "root = \"/r\"\nserve = \"direct\"\n").is_err());
        assert!(parse(Form::NginxModule, "root = \"/r\"\nsettle = \"1s\"\n").is_err());
    }

    #[test]
    fn form_specific_values() {
        for (inv, want) in [
            ("\"4h\"", Inventory::Interval(Seconds(4 * 3600))),
            ("3600", Inventory::Interval(Seconds(3600))),
            ("\"@daily\"", Inventory::Cron("@daily".into())),
            ("\"*/15  * * * *\"", Inventory::Cron("*/15 * * * *".into())),
        ] {
            let c = parse(Form::Watch, &format!("root = \"/r\"\ninventory = {inv}\n")).unwrap();
            assert_eq!(c.watch.unwrap().inventory, want, "{inv}");
        }
        for bad in ["\"@often\"", "\"0 3 * *\"", "\"0s\"", "\"5x\""] {
            assert!(
                parse(Form::Watch, &format!("root = \"/r\"\ninventory = {bad}\n")).is_err(),
                "{bad}"
            );
        }
        let c = parse(
            Form::ServerLocal,
            "root = \"/r\"\nlisten = \"unix:/run/imagenext/s.sock\"\n",
        )
        .unwrap();
        assert_eq!(c.server.unwrap().listen, Listen::Unix("/run/imagenext/s.sock".into()));
        for bad in ["\"8090\"", "\"unix:rel.sock\"", "\"host:port\""] {
            assert!(parse(Form::ServerLocal, &format!("root = \"/r\"\nlisten = {bad}\n")).is_err());
        }
        let p = parse(Form::ServerProxy, "origin = \"http://10.0.0.5:8080/base\"\n").unwrap();
        assert_eq!(p.site, "10.0.0.5-8080");
        let s = p.server.unwrap();
        assert_eq!(s.origin_host, "10.0.0.5:8080");
        assert_eq!(s.origin.unwrap().path, "/base");
        for bad in ["\"ftp://x\"", "\"https://\"", "\"https://u@x\"", "\"http://x:99999\""] {
            assert!(parse(Form::ServerProxy, &format!("origin = {bad}\n")).is_err(), "{bad}");
        }
        let no_token = Config::parse(Form::Php, "", Path::new("/h/imagenext"), &linux()).unwrap();
        assert_eq!(
            no_token.php.unwrap().admin_token_sha256,
            "",
            "no token: imagenext.php keeps it in config.php, out of effective.toml"
        );
        assert!(Config::parse(
            Form::Php,
            "admin_token_sha256 = \"abc\"\n",
            Path::new("/h/imagenext"),
            &linux()
        )
        .is_err());
    }

    #[test]
    fn effective_files_name_their_form() {
        let t = "form = \"nginx\"\nroot = \"/var/www/html\"\n";
        let c = parse(Form::Batch, t).unwrap();
        assert_eq!(c.form, Form::NginxModule, "the batch reads any form's effective.toml");
        assert_eq!(c.cache_dir, Path::new("/var/lib/imagenext/var-www-html/cache"));
        assert!(parse(Form::Watch, t).is_err(), "other forms only read their own");
        assert!(parse(Form::NginxModule, t).is_ok());
    }

    #[test]
    fn module_directives() {
        assert_eq!(directive_name("webp.quality"), "ImageNextWebpQuality");
        assert_eq!(directive_name("cache_dir"), "ImageNextCacheDir");
        assert_eq!(directive_name("log.max_size_mb"), "ImageNextLogMaxSizeMb");
        assert_eq!(key_for_directive("imagenextwebpquality"), Some("webp.quality"));
        assert_eq!(key_for_directive("ImageNext"), None);
        let mut i = Input::default();
        i.set("root", "/var/www/html").unwrap();
        i.set("policy", "avif").unwrap();
        i.set("webp.quality", "75").unwrap();
        i.set("exclude", "raw/**  tmp/**").unwrap();
        i.set("debug_header", "On").unwrap();
        i.set("short_cache", "5s").unwrap();
        i.set("min_free", "2GB").unwrap();
        i.set("file_mode", "0640").unwrap();
        i.set("log.level", "debug").unwrap();
        assert!(i.set("nonsense", "1").is_err());
        assert!(i.set("jobs", "many").is_err());
        assert!(i.set("policy", "jpegxl").is_err());
        assert!(i.set("debug_header", "maybe").is_err());
        let c = Config::from_input(Form::ApacheModule, i, Path::new("/"), &linux()).unwrap();
        assert_eq!(c.policy, Policy::Avif);
        assert_eq!(c.webp.quality, 75.0);
        assert_eq!(c.exclude, vec!["raw/**", "tmp/**"]);
        assert!(c.debug_header);
        assert_eq!(c.min_free, Size(2 << 30));
        assert_eq!(c.log.level, LogLevel::Debug);
        assert!(server_config_only("cache_dir") && !server_config_only("policy"));
    }

    #[test]
    fn hash_tracks_conversion_settings_only() {
        let a = parse(Form::Batch, MIN).unwrap();
        let mut b = a.clone();
        b.jobs = 4;
        b.records_max_readers = 10;
        b.avif.threads = 8;
        b.exclude = vec!["x/**".into()];
        b.short_cache = Some(Seconds(5));
        assert_eq!(
            a.conversion_hash(),
            b.conversion_hash(),
            "operational settings do not count"
        );
        b.webp.quality = 70.0;
        assert_ne!(a.conversion_hash(), b.conversion_hash());
        for change in [
            |c: &mut Config| c.policy = Policy::Smallest,
            |c: &mut Config| c.max_pixels = 1,
            |c: &mut Config| c.compare_inode = true,
            |c: &mut Config| c.avif.quality = 1,
            |c: &mut Config| c.icc = IccPolicy::ConvertToSrgb,
        ] {
            let mut c = a.clone();
            change(&mut c);
            assert_ne!(a.conversion_hash(), c.conversion_hash());
        }
    }

    #[test]
    fn locate_order() {
        let p = linux();
        let (path, how) = locate(Form::Server, Some(Path::new("/x.toml")), &p);
        assert_eq!((path.as_path(), how), (Path::new("/x.toml"), Found::Option));
        if std::env::var_os("IMAGENEXT_CONFIG").is_none() {
            let (path, how) = locate(Form::Watch, None, &p);
            assert_eq!(
                (path.as_path(), how),
                (Path::new("/etc/imagenext/watch.toml"), Found::Default)
            );
        }
    }

    #[test]
    fn rejects_out_of_range_numbers() {
        for extra in [
            "min_saving = nan\n",
            "min_saving = -0.1\n",
            "min_saving = 1.0\n",
            "[webp]\nquality = nan\n",
            "[webp]\nquality = -1\n",
            "[avif]\nquality = 101\n",
            "[avif]\nthreads = 257\n",
            "[avif]\nquality = -1\n",
            "max_pixels = 0\n",
            "max_frames = 0\n",
            "min_size = \"10MB\"\nmax_size = \"5MB\"\n",
            "records_max_readers = 0\n",
            "records_map_size_mb = 0\n",
            "[log]\nmax_size_mb = 0\n",
            "group = \"   \"\n",
            "jobs = -1\n",
            "jobs = 1.5\n",
            "policy = \"WEBP\"\n",
            "extensions = \"jpg\"\n",
        ] {
            let text = format!("{MIN}{extra}");
            let e = parse(Form::Batch, &text).expect_err(extra);
            assert_eq!(e.exit_code(), 2, "{extra}");
        }
        for ok in [
            "min_saving = 0.0\n",
            "min_saving = 0.999\n",
            "[webp]\nquality = 0\n",
            "[webp]\nquality = 100\n",
            "[avif]\nthreads = 256\n",
            "extensions = [\"JPG\", \"Jpeg\", \"jfif\", \"jpe\", \"png\", \"gif\"]\n",
            "file_mode = \"0600\"\ndir_mode = \"0700\"\n",
        ] {
            let text = format!("{MIN}{ok}");
            assert!(parse(Form::Batch, &text).is_ok(), "{ok}");
        }
        let c = parse(Form::Batch, &format!("{MIN}extensions = [\"JPG\"]\n")).unwrap();
        assert!(c.is_image_extension("jpg") && c.is_image_extension("JPG") && !c.is_image_extension("png"));
    }

    #[test]
    fn os_specific_rules() {
        let text = format!("{MIN}compare_inode = true\n");
        assert!(Config::parse(Form::Batch, &text, Path::new("/etc/imagenext"), &linux()).is_ok());
        let windows = Platform::for_os(Os::Windows);
        let e = Config::parse(
            Form::Batch,
            "root = 'C:\\www'\ncompare_inode = true\n",
            Path::new("C:\\"),
            &windows,
        );
        assert!(e.is_err());
        // Relative paths need an absolute base.
        assert!(Config::parse(Form::Batch, "root = \"html\"\n", Path::new("rel"), &linux()).is_err());
    }

    #[test]
    fn directives_set_one_key_at_a_time() {
        let mut i = Input::default();
        i.set("policy", "smallest").unwrap();
        i.set("jobs", " 3 ").unwrap();
        i.set("min_saving", "0.25").unwrap();
        i.set("extensions", "jpg  png").unwrap();
        i.set("webp.quality", "80").unwrap();
        i.set("compare_inode", "on").unwrap();
        assert!(matches!(i.set("nope", "1"), Err(Error::Config(m)) if m.contains("unknown setting")));
        assert!(matches!(i.set("webp.nope", "1"), Err(Error::Config(_))));
        assert!(matches!(i.set("jobs", "many"), Err(Error::Config(m)) if m.contains("whole number")));
        assert!(matches!(i.set("compare_inode", "perhaps"), Err(Error::Config(m)) if m.contains("on or off")));
        assert!(matches!(i.set("min_saving", "lots"), Err(Error::Config(_))));
        assert!(matches!(i.set("policy", "jpegxl"), Err(Error::Config(m)) if m.starts_with("policy:")));
        assert!(i.set_value("nope", toml::Value::Integer(1)).is_err());
        let mut keys = i.keys();
        keys.sort();
        assert_eq!(
            keys,
            [
                "compare_inode",
                "extensions",
                "jobs",
                "min_saving",
                "policy",
                "webp.quality"
            ]
        );
        i.root = Some(PathBuf::from("/var/www/html"));
        let c = Config::from_input(Form::Batch, i, Path::new("/"), &linux()).unwrap();
        assert_eq!((c.policy, c.jobs, c.min_saving), (Policy::Smallest, 3, 0.25));
        assert_eq!(c.extensions, ["jpg", "png"]);
        assert_eq!(c.webp.quality, 80.0);
        assert!(c.compare_inode && c.uses_records());
    }

    #[test]
    fn form_names_and_files() {
        for f in [
            Form::Watch,
            Form::Batch,
            Form::Php,
            Form::ApacheModule,
            Form::NginxModule,
            Form::ServerLocal,
        ] {
            assert_eq!(Form::from_name(f.name()), Some(f), "{f:?}");
        }
        // `origin` makes a server proxy, not its name.
        assert_eq!(Form::from_name(Form::ServerProxy.name()), Some(Form::ServerLocal));
        assert_eq!(Form::from_name("cgi"), None);
        assert_eq!(Form::Watch.config_file_name(), Some("watch.toml"));
        assert_eq!(Form::Batch.config_file_name(), Some("batch.toml"));
        assert_eq!(Form::ServerProxy.config_file_name(), Some("server.toml"));
        assert_eq!(Form::Php.config_file_name(), None);
        assert!(Form::Php.cache_in_root_by_default() && !Form::ServerLocal.cache_in_root_by_default());
    }
}
