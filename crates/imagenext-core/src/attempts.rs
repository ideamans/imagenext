//! Conversions that never came back: an encoder crash or the kernel's out-of-memory killer ends the process before
//! the variant or the mark is written, so the next request, event or run would convert the same image again, and die
//! again, for ever.
//!
//! [`begin`] counts a conversion in `<state_dir>/attempts/<hash of the path>` *before* it starts; the count is
//! removed when the [`Attempt`] is dropped, however the conversion ended (a panic included). Only a process that died
//! leaves it. After [`MAX_ABORTED`] such deaths for the same contents and settings, [`Attempt::give_up`] is true: the
//! caller records a failure (a `.none` mark: the original is served) instead of trying again. `reset`, a replaced
//! original or other conversion settings start afresh.

use std::path::{Path, PathBuf};

use sha1::{Digest, Sha1};

use crate::error::Result;
use crate::layout::RelPath;
use crate::perms::{self, AtomicWrite, Perms};

/// Deaths in a row after which an image is given up. More than one: a stopped service or a reboot in the middle of
/// a conversion counts as well.
pub const MAX_ABORTED: u32 = 3;

pub fn attempts_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("attempts")
}

/// A conversion being attempted; dropping it says that the process survived.
#[derive(Debug)]
pub struct Attempt {
    path: PathBuf,
    aborted: u32,
}

impl Attempt {
    /// How many earlier attempts at the same contents ended with the process.
    pub fn aborted(&self) -> u32 {
        self.aborted
    }

    /// Do not convert: record a failure.
    pub fn give_up(&self) -> bool {
        self.aborted >= MAX_ABORTED
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn path_of(state_dir: &Path, rel: &RelPath) -> PathBuf {
    let h = Sha1::digest(rel.as_str().as_bytes());
    let name: String = h.iter().map(|b| format!("{b:02x}")).collect();
    attempts_dir(state_dir).join(name)
}

/// Counts an attempt at converting `rel`. `key` identifies the contents and the conversion settings.
pub fn begin(state_dir: &Path, rel: &RelPath, key: &str, perms: &Perms) -> Result<Attempt> {
    let path = path_of(state_dir, rel);
    let aborted = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| {
            let (k, n) = t.trim_end().split_once('\n')?;
            (k == key).then(|| n.parse().ok())?
        })
        .unwrap_or(0u32);
    perms::create_dir_all(&attempts_dir(state_dir), perms)?;
    let text = format!("{key}\n{}\n", aborted.saturating_add(1));
    perms::write_atomic(
        &path,
        AtomicWrite {
            bytes: text.as_bytes(),
            perms: *perms,
            modified: None,
            on_retry: None,
        },
    )?;
    Ok(Attempt { path, aborted })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_deaths_count_and_other_contents_start_afresh() {
        let t = tempfile::tempdir().unwrap();
        let rel = RelPath::parse("img/a.png").unwrap();
        let begin = |key: &str| begin(t.path(), &rel, key, &Perms::inherit()).unwrap();
        // Attempts that end (well or not) leave nothing.
        for _ in 0..5 {
            assert_eq!(begin("k1").aborted(), 0);
        }
        // `forget` = the process died.
        for n in 0..MAX_ABORTED {
            let a = begin("k1");
            assert_eq!(a.aborted(), n);
            assert!(!a.give_up());
            std::mem::forget(a);
        }
        let a = begin("k2");
        assert_eq!(a.aborted(), 0, "a replaced original");
        std::mem::forget(a);
        for _ in 1..MAX_ABORTED {
            std::mem::forget(begin("k2"));
        }
        let a = begin("k2");
        assert!(a.give_up());
        drop(a);
        assert_eq!(begin("k2").aborted(), 0, "the caller recorded the failure");
    }

    #[test]
    fn an_unreadable_count_is_none() {
        let t = tempfile::tempdir().unwrap();
        let rel = RelPath::parse("a.png").unwrap();
        std::fs::create_dir_all(attempts_dir(t.path())).unwrap();
        for text in ["", "k", "k\nx\n", "\n\n"] {
            std::fs::write(path_of(t.path(), &rel), text).unwrap();
            assert_eq!(begin(t.path(), &rel, "k", &Perms::inherit()).unwrap().aborted(), 0);
        }
    }
}
