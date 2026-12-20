//! "Is this still the same original?" without reading the file.
//!
//! Two levels, files first:
//!
//! * **Files** (every form): variants and marks carry the original's
//!   modification time; they are fresh while the times are *equal*
//!   ([`FileStat::same_time`]). Equal, not newer: an original replaced by an
//!   older file is caught too.
//! * **Records** (optional, LMDB): the full fingerprint, size + time +
//!   (opt-in) inode and device ([`FileStat::matches`]).

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// What the file system says about a file, as far as freshness is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStat {
    pub size: u64,
    /// Modification time, whole seconds since the epoch.
    pub mtime: i64,
    /// Nanoseconds of the modification time; 0 where the file system does not
    /// keep them (see [`FileStat::same_time`]).
    #[serde(default)]
    pub mtime_nsec: u32,
    pub inode: Option<u64>,
    pub device: Option<u64>,
}

impl FileStat {
    /// Stats a regular file (following symlinks, like the web server does).
    /// `None` when it does not exist or is not a regular file.
    pub fn of(path: &Path) -> Option<FileStat> {
        let md = std::fs::metadata(path).ok()?;
        if !md.is_file() {
            return None;
        }
        Some(FileStat::from_metadata(&md))
    }

    pub fn from_metadata(md: &std::fs::Metadata) -> FileStat {
        let (mtime, mtime_nsec) = md
            .modified()
            .ok()
            .map(|t| match t.duration_since(UNIX_EPOCH) {
                Ok(d) => (d.as_secs() as i64, d.subsec_nanos()),
                // Before 1970: keep whole seconds only.
                Err(e) => (-(e.duration().as_secs_f64().ceil() as i64), 0),
            })
            .unwrap_or((0, 0));
        #[cfg(unix)]
        let (inode, device) = {
            use std::os::unix::fs::MetadataExt;
            (Some(md.ino()), Some(md.dev()))
        };
        #[cfg(not(unix))]
        let (inode, device) = (None, None);
        FileStat {
            size: md.len(),
            mtime,
            mtime_nsec,
            inode,
            device,
        }
    }

    /// The modification time as a `SystemTime`, to give a variant or mark the
    /// original's time.
    pub fn modified(&self) -> SystemTime {
        if self.mtime >= 0 {
            UNIX_EPOCH + Duration::new(self.mtime as u64, self.mtime_nsec)
        } else {
            UNIX_EPOCH - Duration::from_secs(self.mtime.unsigned_abs())
        }
    }

    /// True when both modification times are the same. Nanoseconds count only
    /// when both sides have them: a cache copied to a file system with
    /// whole-second times must not look stale.
    pub fn same_time(&self, other: &FileStat) -> bool {
        self.mtime == other.mtime
            && (self.mtime_nsec == other.mtime_nsec || self.mtime_nsec == 0 || other.mtime_nsec == 0)
    }

    /// True when `self` (now) still describes the original recorded as `then`.
    pub fn matches(&self, then: &FileStat, use_inode: bool) -> bool {
        self.size == then.size
            && self.same_time(then)
            && (!use_inode || (self.inode == then.inode && self.device == then.device))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_fields() {
        let a = FileStat {
            size: 10,
            mtime: 100,
            mtime_nsec: 5,
            inode: Some(1),
            device: Some(2),
        };
        assert!(a.matches(&a, true));
        assert!(!a.matches(&FileStat { size: 11, ..a }, false));
        assert!(!a.matches(&FileStat { mtime: 99, ..a }, false));
        let replaced = FileStat { inode: Some(9), ..a };
        assert!(a.matches(&replaced, false), "inode is opt-in");
        assert!(!a.matches(&replaced, true));
        assert!(!a.matches(&FileStat { mtime_nsec: 6, ..a }, false), "nanoseconds count");
        assert!(
            a.matches(&FileStat { mtime_nsec: 0, ..a }, false),
            "unless one side has none"
        );
    }

    #[test]
    fn modified_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::write(&a, b"1").unwrap();
        std::fs::write(&b, b"2").unwrap();
        let sa = FileStat::of(&a).unwrap();
        let f = std::fs::OpenOptions::new().write(true).open(&b).unwrap();
        f.set_modified(sa.modified()).unwrap();
        drop(f);
        assert!(FileStat::of(&b).unwrap().same_time(&sa));
    }

    #[test]
    fn stats_files_only() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.jpg");
        std::fs::write(&f, b"12345").unwrap();
        let s = FileStat::of(&f).unwrap();
        assert_eq!(s.size, 5);
        assert!(s.mtime > 1_600_000_000);
        assert!(FileStat::of(dir.path()).is_none());
        assert!(FileStat::of(&dir.path().join("missing")).is_none());
    }
}
