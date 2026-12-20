//! `<state_dir>/settings`: the cache layout version, the hash of the
//! conversion settings the cache was built with, and the cache directory the
//! state belongs to.
//!
//! ```text
//! layout = 3
//! conversion = 3f9a0c1d2e4b5a69
//! cache_dir = /var/www/html/imagenext
//! ```
//!
//! * Another `cache_dir`: the state belongs to another cache; refuse it
//!   ([`Error::StateMismatch`], `state.mismatch`, exit code 2).
//! * Another layout: serve originals, convert nothing ([`Error::CacheLayout`],
//!   `cache.layout`). Only `reset` writes a new layout.
//! * Another conversion hash: the cache is stale (`config.stale`); variants
//!   stay valid images and are served until a reset. The serve decision then
//!   asks for a conversion on every request ([`crate::Decider::with_stale`],
//!   told cheaply by [`StaleWatch`]); the converters that reset by themselves
//!   (imagenext-watch, the modules' converter, imagenext-server) rebuild the cache.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::config::Config;
use crate::error::{Error, Result};
use crate::perms::{create_dir_all, write_atomic, AtomicWrite, Perms};

/// Version of the cache layout: names of variants and marks, their times, the
/// state directory and the record format. Packages sharing a cache must agree
/// on it. 3: state moved out of the cache into `state_dir`.
pub const LAYOUT_VERSION: &str = "3";

pub fn settings_path(state_dir: &Path) -> PathBuf {
    state_dir.join("settings")
}

/// What `<state_dir>/settings` says about a configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsState {
    /// No file yet (nothing converted, or after a reset).
    Missing,
    /// Same layout, same cache, same conversion settings.
    Current,
    /// Built with other conversion settings (`config.stale`).
    Stale { built: String, now: String },
}

impl SettingsState {
    /// The message for `check` and the `config.stale` event of a program that
    /// does not reset by itself (imagenext-batch): what happened and what to do.
    pub fn stale_reason(&self) -> Option<String> {
        self.stale_detail().map(|d| format!("{d}; run `imagenext-batch reset`"))
    }

    /// What happened, without advice: for programs that reset by themselves
    /// (imagenext-watch, imagenext-convert, imagenext-server).
    pub fn stale_detail(&self) -> Option<String> {
        match self {
            SettingsState::Stale { built, now } => Some(format!(
                "the cache was built with other conversion settings ({built} != {now})"
            )),
            _ => None,
        }
    }

    pub fn is_stale(&self) -> bool {
        matches!(self, SettingsState::Stale { .. })
    }
}

/// The parsed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    pub layout: String,
    pub conversion: String,
    pub cache_dir: Option<PathBuf>,
}

/// Reads the file; `None` when there is none.
pub fn read(state_dir: &Path) -> Result<Option<Recorded>> {
    let path = settings_path(state_dir);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::io(&path, e)),
    };
    let value = |key: &str| {
        text.lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim().to_string())
    };
    Ok(Some(Recorded {
        layout: value("layout").unwrap_or_else(|| "?".into()),
        conversion: value("conversion").unwrap_or_else(|| "?".into()),
        cache_dir: value("cache_dir").map(PathBuf::from),
    }))
}

/// Checks the state directory against `config`.
///
/// Errors: [`Error::CacheLayout`] for an unknown layout (serve originals,
/// convert nothing), [`Error::StateMismatch`] for another cache directory.
pub fn check(config: &Config) -> Result<SettingsState> {
    let Some(r) = read(&config.state_dir)? else {
        return Ok(SettingsState::Missing);
    };
    if r.layout != LAYOUT_VERSION {
        return Err(Error::CacheLayout {
            state_dir: config.state_dir.display().to_string(),
            found: r.layout,
        });
    }
    match &r.cache_dir {
        Some(c) if c == &config.cache_dir => {}
        other => {
            return Err(Error::StateMismatch {
                state_dir: config.state_dir.display().to_string(),
                recorded: other
                    .as_ref()
                    .map(|c| c.display().to_string())
                    .unwrap_or_else(|| "?".into()),
                configured: config.cache_dir.display().to_string(),
            })
        }
    }
    let now = config.conversion_hash();
    if r.conversion != now {
        return Ok(SettingsState::Stale {
            built: r.conversion,
            now,
        });
    }
    Ok(SettingsState::Current)
}

/// Writes the file for `config` (creating the state directory), replacing
/// any. Called by the worker when there is none, and after a reset.
pub fn write(config: &Config) -> Result<()> {
    let perms = Perms::state(config)?;
    create_dir_all(&config.state_dir, &perms)?;
    let text = format!(
        "layout = {LAYOUT_VERSION}\nconversion = {}\ncache_dir = {}\n",
        config.conversion_hash(),
        config.cache_dir.display()
    );
    write_atomic(
        &settings_path(&config.state_dir),
        AtomicWrite {
            bytes: text.as_bytes(),
            perms,
            modified: None,
            on_retry: None,
        },
    )
}

/// Writes the file if there is none; returns the state as [`check`] does.
pub fn record(config: &Config) -> Result<SettingsState> {
    match check(config)? {
        SettingsState::Missing => {
            write(config)?;
            Ok(SettingsState::Current)
        }
        other => Ok(other),
    }
}

/// `Some(explanation)` when the cache should be reset (kept for callers
/// that only want the message).
pub fn stale_reason(config: &Config) -> Result<Option<String>> {
    Ok(check(config)?.stale_reason())
}

/// Tells the serve decision whether the cache is stale (`config.stale`) without
/// reading `<state_dir>/settings` on every request: the file is read again at
/// most once per `interval` (default one second), by one thread at a time;
/// the others take the last answer. Errors (an unknown layout, another cache
/// directory) count as not stale: they are reported where the site is opened.
pub struct StaleWatch {
    interval: Duration,
    stale: AtomicBool,
    next: Mutex<Option<Instant>>,
}

impl Default for StaleWatch {
    fn default() -> Self {
        StaleWatch::new(Duration::from_secs(1))
    }
}

impl StaleWatch {
    pub fn new(interval: Duration) -> StaleWatch {
        StaleWatch {
            interval,
            stale: AtomicBool::new(false),
            next: Mutex::new(None),
        }
    }

    /// Whether the cache of `config` is stale, as of at most `interval` ago.
    pub fn is_stale(&self, config: &Config) -> bool {
        self.is_stale_at(config, Instant::now())
    }

    /// [`is_stale`](Self::is_stale) with an injected clock (tests).
    pub fn is_stale_at(&self, config: &Config, now: Instant) -> bool {
        if let Ok(mut next) = self.next.try_lock() {
            if next.is_none_or(|n| now >= n) {
                *next = Some(now + self.interval);
                let stale = check(config).map(|s| s.is_stale()).unwrap_or(false);
                self.stale.store(stale, Ordering::Relaxed);
            }
        }
        self.stale.load(Ordering::Relaxed)
    }

    /// Forgets the last answer: the next call reads the file (after a reset).
    pub fn invalidate(&self) {
        if let Ok(mut next) = self.next.lock() {
            *next = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Form;
    use crate::platform::{Os, Platform};

    fn config(dir: &Path) -> Config {
        let text = format!(
            "root = \"{}\"\nstate_dir = \"{}\"\n",
            dir.join("root").display(),
            dir.join("state").display()
        );
        Config::parse(Form::Batch, &text, dir, &Platform::for_os(Os::Linux)).unwrap()
    }

    #[test]
    fn notices_changed_settings() {
        let dir = tempfile::tempdir().unwrap();
        let c = config(dir.path());
        assert_eq!(check(&c).unwrap(), SettingsState::Missing);
        assert_eq!(record(&c).unwrap(), SettingsState::Current);
        let mut other = c.clone();
        other.webp.quality = 50.0;
        assert!(check(&other).unwrap().stale_reason().unwrap().contains("reset"));
        record(&other).unwrap();
        assert!(
            stale_reason(&other).unwrap().is_some(),
            "the first settings stay until a reset"
        );
        let mut ops = c.clone();
        ops.jobs = 8;
        assert_eq!(
            check(&ops).unwrap(),
            SettingsState::Current,
            "operational settings do not count"
        );
    }

    #[test]
    fn the_watch_reads_the_file_at_most_once_per_interval() {
        let dir = tempfile::tempdir().unwrap();
        let c = config(dir.path());
        let w = StaleWatch::new(Duration::from_secs(1));
        let t = Instant::now();
        assert!(!w.is_stale_at(&c, t), "no settings yet");
        record(&c).unwrap();
        let mut other = c.clone();
        other.webp.quality = 50.0;
        // Another process built the cache with other settings: seen after the interval only.
        let w = StaleWatch::new(Duration::from_secs(1));
        assert!(w.is_stale_at(&other, t));
        write(&other).unwrap(); // the converter reset and rebuilt it
        assert!(w.is_stale_at(&other, t + Duration::from_millis(500)), "cached");
        assert!(!w.is_stale_at(&other, t + Duration::from_secs(1)), "read again");
        write(&c).unwrap();
        assert!(!w.is_stale_at(&other, t + Duration::from_millis(1500)));
        w.invalidate();
        assert!(w.is_stale_at(&other, t + Duration::from_millis(1500)));
    }

    #[test]
    fn stale_messages_name_the_reset_only_for_those_who_do_not_reset() {
        let s = SettingsState::Stale {
            built: "a".into(),
            now: "b".into(),
        };
        assert!(s.stale_reason().unwrap().contains("imagenext-batch reset"));
        assert!(!s.stale_detail().unwrap().contains("reset"));
        assert_eq!(SettingsState::Current.stale_detail(), None);
    }

    #[test]
    fn refuses_another_cache_and_another_layout() {
        let dir = tempfile::tempdir().unwrap();
        let c = config(dir.path());
        record(&c).unwrap();
        let mut moved = c.clone();
        moved.cache_dir = dir.path().join("elsewhere");
        let e = check(&moved).unwrap_err();
        assert!(matches!(e, Error::StateMismatch { .. }), "{e}");
        assert_eq!(e.exit_code(), 2);
        assert_eq!(e.event(), Some("state.mismatch"));

        let p = settings_path(&c.state_dir);
        let text = std::fs::read_to_string(&p).unwrap().replace("layout = 3", "layout = 9");
        std::fs::write(&p, text).unwrap();
        let e = check(&c).unwrap_err();
        assert!(matches!(e, Error::CacheLayout { ref found, .. } if found == "9"), "{e}");
        assert_eq!(e.event(), Some("cache.layout"));
    }

    #[cfg(unix)]
    #[test]
    fn state_is_owner_and_group_only() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let c = config(dir.path());
        write(&c).unwrap();
        assert_eq!(std::fs::metadata(&c.state_dir).unwrap().mode() & 0o7777, 0o2770);
        assert_eq!(
            std::fs::metadata(settings_path(&c.state_dir)).unwrap().mode() & 0o777,
            0o660
        );
    }

    #[test]
    fn damaged_files() {
        let dir = tempfile::tempdir().unwrap();
        let c = config(dir.path());
        std::fs::create_dir_all(&c.state_dir).unwrap();
        let p = settings_path(&c.state_dir);
        // Empty or foreign content: the layout is unknown, never silently current.
        for text in ["", "garbage\n", "layout=3\n", "LAYOUT = 3\nconversion = x\n"] {
            std::fs::write(&p, text).unwrap();
            let r = check(&c);
            assert!(
                matches!(r, Err(Error::CacheLayout { .. }) | Err(Error::StateMismatch { .. })),
                "{text:?}: {r:?}"
            );
        }
        // Spaces around `=` and a trailing slash on the path do not matter.
        std::fs::write(
            &p,
            format!(
                "  layout=3 \nconversion =  {}\ncache_dir= {}/\nunknown = 1\n",
                c.conversion_hash(),
                c.cache_dir.display()
            ),
        )
        .unwrap();
        assert_eq!(check(&c).unwrap(), SettingsState::Current);
        // No cache_dir recorded: refused, not adopted.
        std::fs::write(&p, format!("layout = 3\nconversion = {}\n", c.conversion_hash())).unwrap();
        match check(&c) {
            Err(Error::StateMismatch { recorded, .. }) => assert_eq!(recorded, "?"),
            other => panic!("{other:?}"),
        }
        assert!(record(&c).is_err(), "record does not overwrite a foreign file");
        // A directory where the file should be.
        std::fs::remove_file(&p).unwrap();
        std::fs::create_dir(&p).unwrap();
        assert!(matches!(read(&c.state_dir), Err(Error::Io { .. })));
        let w = StaleWatch::default();
        assert!(!w.is_stale(&c), "errors count as not stale");
    }
}
