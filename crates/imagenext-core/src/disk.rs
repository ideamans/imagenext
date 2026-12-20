//! `min_free`: stop converting while free space on the file system of
//! `cache_dir` is low. The converter checks before each image; watch once a
//! minute while idle; the server and the modules once every 100 image
//! requests ([`DiskGuard::tick`]); PHP before it starts its converter.
//! Transitions are logged once: `disk.low` (warn) and `disk.ok` (info).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::config::Config;
use crate::log::{events, Event, Logger};
use crate::perms::free_space;
use crate::size::Size;

/// How often [`DiskGuard::tick`] really checks.
pub const REQUESTS_PER_CHECK: u64 = 100;

/// Tracks free space for one cache directory. Share it between threads.
#[derive(Debug)]
pub struct DiskGuard {
    path: PathBuf,
    min_free: Size,
    low: AtomicBool,
    requests: AtomicU64,
    /// Overrides the measured free space (tests).
    fake_free: Option<std::sync::Mutex<u64>>,
}

impl DiskGuard {
    pub fn new(config: &Config) -> DiskGuard {
        DiskGuard::for_path(&config.cache_dir, config.min_free)
    }

    pub fn for_path(path: &Path, min_free: Size) -> DiskGuard {
        DiskGuard {
            path: path.to_path_buf(),
            min_free,
            low: AtomicBool::new(false),
            requests: AtomicU64::new(0),
            fake_free: None,
        }
    }

    /// A guard whose free space is set by [`DiskGuard::set_free`] (tests).
    pub fn fake(min_free: Size, free: u64) -> DiskGuard {
        DiskGuard {
            fake_free: Some(std::sync::Mutex::new(free)),
            ..DiskGuard::for_path(Path::new("."), min_free)
        }
    }

    pub fn set_free(&self, free: u64) {
        if let Some(f) = &self.fake_free {
            *f.lock().unwrap() = free;
        }
    }

    /// Free bytes now, if known.
    pub fn free(&self) -> Option<u64> {
        match &self.fake_free {
            Some(f) => Some(*f.lock().unwrap()),
            None => free_space(&self.path),
        }
    }

    /// Checks now; true when conversions may run. Logs `disk.low` / `disk.ok`
    /// on a change. An unknown free space counts as enough.
    pub fn check(&self, log: &Logger) -> bool {
        if self.min_free.0 == 0 {
            return true;
        }
        let free = self.free();
        let low = free.is_some_and(|f| f < self.min_free.0);
        let was = self.low.swap(low, Ordering::Relaxed);
        if low && !was {
            log.emit(
                Event::warn(events::DISK_LOW)
                    .field("free", free.unwrap_or(0))
                    .field("min_free", self.min_free.to_string())
                    .text(format!(
                        "free space {} below min_free {}; conversions stop and originals are served",
                        Size(free.unwrap_or(0)).human(),
                        self.min_free
                    )),
            );
        } else if !low && was {
            log.emit(
                Event::info(events::DISK_OK)
                    .field("free", free.unwrap_or(0))
                    .text(format!(
                        "free space {} is back above min_free; conversions resume",
                        Size(free.unwrap_or(0)).human()
                    )),
            );
        }
        !low
    }

    /// The last result, without checking.
    pub fn is_low(&self) -> bool {
        self.low.load(Ordering::Relaxed)
    }

    /// For the server and the modules: call on every image request; checks
    /// once every [`REQUESTS_PER_CHECK`] calls (and on the first). True when
    /// conversions may start.
    pub fn tick(&self, log: &Logger) -> bool {
        let n = self.requests.fetch_add(1, Ordering::Relaxed);
        if n.is_multiple_of(REQUESTS_PER_CHECK) {
            self.check(log)
        } else {
            !self.is_low()
        }
    }
}

impl Size {
    /// `1.5 GB`-style text for messages.
    pub fn human(self) -> String {
        let b = self.0 as f64;
        let k = 1024.0;
        if b >= k * k * k {
            format!("{:.1} GB", b / (k * k * k))
        } else if b >= k * k {
            format!("{:.1} MB", b / (k * k))
        } else {
            format!("{:.0} KB", b / k)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::{LogFormat, LogLevel};

    #[test]
    fn logs_transitions_once() {
        let (log, lines) = Logger::memory("batch", LogLevel::Info, LogFormat::Text);
        let g = DiskGuard::fake(Size(1000), 5000);
        assert!(g.check(&log));
        g.set_free(10);
        assert!(!g.check(&log));
        assert!(!g.check(&log));
        assert!(!g.tick(&log));
        g.set_free(5000);
        assert!(!g.tick(&log), "not checked again before 100 requests");
        assert!(g.check(&log));
        let l = lines.lock().unwrap();
        assert_eq!(l.len(), 2, "{l:?}");
        assert!(l[0].contains("disk.low") && l[1].contains("disk.ok"));
    }

    #[test]
    fn zero_disables() {
        let g = DiskGuard::fake(Size(0), 0);
        assert!(g.check(&Logger::null()));
    }

    #[test]
    fn ticks_check_every_hundredth_request() {
        let (log, lines) = Logger::memory("server", LogLevel::Info, LogFormat::Text);
        let g = DiskGuard::fake(Size(1000), 10);
        assert!(!g.tick(&log), "the first request checks");
        g.set_free(5000);
        for _ in 1..REQUESTS_PER_CHECK {
            assert!(!g.tick(&log));
        }
        assert!(g.tick(&log), "request 101 checks again");
        assert!(!g.is_low());
        assert_eq!(lines.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_real_directory_has_free_space() {
        let dir = tempfile::tempdir().unwrap();
        let g = DiskGuard::for_path(&dir.path().join("not/yet"), Size(1));
        assert!(g.free().is_some_and(|f| f > 0));
        assert!(g.check(&Logger::null()));
        g.set_free(0); // ignored for a real guard
        assert!(g.check(&Logger::null()));
    }
}
