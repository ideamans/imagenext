//! At most `jobs` conversions at once per site, across processes (server
//! threads, PHP and module converters), without a daemon.
//!
//! A slot is a [lock](crate::lock) at `<state_dir>/slots/<n>.lock` holding the
//! PID, host and the image. Two conversions of one image may still overlap in
//! rare races; that is harmless (temporary file + rename).

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::error::Result;
use crate::layout::RelPath;
use crate::lock::{read_holder, stale_reason_on, try_lock_on, Holder, Host, Lock, ThisHost, TryLock};
use crate::perms::{create_dir_all, Perms};
use crate::{Config, FileStat};

pub use crate::lock::STALE_AFTER;

pub fn slots_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("slots")
}

/// `<state_dir>/restamp.lock`: held while a converter re-stamps the whole site after a deploy rewrote the
/// originals' times (`restamp.sweep`). Re-stamping reads and hashes files; it decodes and encodes nothing, so it
/// takes no slot.
pub fn restamp_lock_path(state_dir: &Path) -> PathBuf {
    state_dir.join("restamp.lock")
}

/// Whether a re-stamp of the whole site runs now (its lock is held and not stale).
pub fn restamp_running(state_dir: &Path, now: SystemTime) -> bool {
    let p = restamp_lock_path(state_dir);
    read_holder(&p).is_some_and(|h| stale_reason_on(&p, &h, now, &ThisHost).is_none())
}

/// Whether to start the converter for `rel` although every slot is busy: each wanted format has a variant or
/// mark, and one of them carries another time than the original. That is what a deploy that rewrote the file
/// (checkout, `rsync -a`) leaves; the converter then re-stamps without a slot when the contents are the same
/// (and the whole site with it), and gives up on a real conversion when the slots are still busy. Files only (at
/// most two `stat`s per format): call it only when the slots are busy. `false` while a re-stamp of the site runs,
/// and with `records = "off"` (no digest to compare).
pub fn worth_starting_when_busy(config: &Config, rel: &RelPath, original: &FileStat, now: SystemTime) -> bool {
    // Re-stamping needs the digest in the records: without them the converter could only convert.
    config.records != crate::Records::Off
        && looks_rewritten(config, rel, original)
        && !restamp_running(&config.state_dir, now)
}

/// Each wanted format of `rel` has a variant or mark, and one of them carries another time than `original`: what a
/// deploy that rewrote the file leaves (or a replacement of the image). Files only, at most two `stat`s per format.
pub fn looks_rewritten(config: &Config, rel: &RelPath, original: &FileStat) -> bool {
    let cache = &config.cache_dir;
    let mut differs = false;
    for &f in config.wanted_formats() {
        let found = [rel.variant_path(cache, f), rel.mark_path(cache, f)]
            .iter()
            .find_map(|p| FileStat::of(p));
        match found {
            Some(s) => differs |= !s.same_time(original),
            None => return false,
        }
    }
    differs
}

/// The result of [`acquire`].
#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum Acquired {
    /// Convert now; the slot is released when this is dropped. Check
    /// [`Slot::took_over`] to log `lock.stale`.
    Slot(Slot),
    /// This image is being converted by someone else.
    AlreadyConverting,
    /// Every slot is busy: convert nothing (a later request tries again).
    Busy,
}

/// A held slot.
#[derive(Debug)]
pub struct Slot(Lock);

impl Slot {
    pub fn path(&self) -> &Path {
        self.0.path()
    }
    /// The previous holder and why it was stale, when this slot was taken over.
    pub fn took_over(&self) -> Option<&(Holder, String)> {
        self.0.took_over()
    }
}

/// Takes one of `jobs` slots to convert `rel`. `perms` are the state
/// directory's ([`Perms::state`]). `now` is injected so tests can age slots.
pub fn acquire(state_dir: &Path, jobs: usize, rel: &RelPath, perms: &Perms, now: SystemTime) -> Result<Acquired> {
    acquire_on(state_dir, jobs, rel, perms, now, &ThisHost)
}

/// [`acquire`] from `host` (which PID and name go into the slot, and whether
/// the holders of the other slots still run).
pub fn acquire_on(
    state_dir: &Path,
    jobs: usize,
    rel: &RelPath,
    perms: &Perms,
    now: SystemTime,
    host: &dyn Host,
) -> Result<Acquired> {
    let dir = slots_dir(state_dir);
    create_dir_all(&dir, perms)?;
    let paths: Vec<PathBuf> = (0..jobs.max(1)).map(|n| dir.join(format!("{n}.lock"))).collect();
    for p in &paths {
        if let Some(h) = read_holder(p) {
            if h.path.as_deref() == Some(rel.as_str()) && stale_reason_on(p, &h, now, host).is_none() {
                return Ok(Acquired::AlreadyConverting);
            }
        }
    }
    for p in &paths {
        if let TryLock::Acquired(l) = try_lock_on(p, Some(rel.as_str()), perms, now, host)? {
            return Ok(Acquired::Slot(Slot(l)));
        }
    }
    Ok(Acquired::Busy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn rel(s: &str) -> RelPath {
        RelPath::parse(s).unwrap()
    }

    fn get(dir: &Path, jobs: usize, r: &str, now: SystemTime) -> Acquired {
        acquire(dir, jobs, &rel(r), &Perms::inherit(), now).unwrap()
    }

    #[test]
    fn at_most_jobs_and_no_twins() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let a = get(dir.path(), 2, "a.jpg", now);
        assert!(matches!(a, Acquired::Slot(_)));
        assert!(matches!(get(dir.path(), 2, "a.jpg", now), Acquired::AlreadyConverting));
        let b = get(dir.path(), 2, "b.jpg", now);
        assert!(matches!(b, Acquired::Slot(_)));
        assert!(matches!(get(dir.path(), 2, "c.jpg", now), Acquired::Busy));
        drop(a);
        assert!(matches!(get(dir.path(), 2, "c.jpg", now), Acquired::Slot(_)));
    }

    #[test]
    fn a_stale_holder_is_taken_over() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let held = get(dir.path(), 1, "a.jpg", now);
        std::mem::forget(held); // the holder stops refreshing
        assert!(matches!(get(dir.path(), 1, "b.jpg", now), Acquired::Busy));
        let later = now + STALE_AFTER + Duration::from_secs(1);
        match get(dir.path(), 1, "a.jpg", later) {
            Acquired::Slot(s) => assert!(s.took_over().is_some(), "a stale twin does not block the image"),
            other => panic!("{other:?}"),
        }
    }

    struct FakeHost(Vec<u32>);

    impl Host for FakeHost {
        fn name(&self) -> String {
            "web1".into()
        }
        fn pid(&self) -> u32 {
            1000
        }
        fn alive(&self, pid: u32) -> bool {
            self.0.contains(&pid)
        }
    }

    fn plant(dir: &Path, n: usize, pid: u32, host: &str, image: &str) {
        std::fs::create_dir_all(slots_dir(dir)).unwrap();
        std::fs::write(
            slots_dir(dir).join(format!("{n}.lock")),
            format!("pid={pid}\nhost={host}\ntoken=t{n}\npath={image}\n"),
        )
        .unwrap();
    }

    fn get_on(dir: &Path, jobs: usize, r: &str, host: &FakeHost) -> Acquired {
        acquire_on(dir, jobs, &rel(r), &Perms::inherit(), SystemTime::now(), host).unwrap()
    }

    #[test]
    fn zero_jobs_still_means_one_slot() {
        let dir = tempfile::tempdir().unwrap();
        let a = get(dir.path(), 0, "a.jpg", SystemTime::now());
        assert!(matches!(a, Acquired::Slot(_)));
        assert!(matches!(get(dir.path(), 0, "b.jpg", SystemTime::now()), Acquired::Busy));
    }

    #[test]
    fn a_dead_converter_frees_its_slot_and_its_image() {
        let dir = tempfile::tempdir().unwrap();
        // Slot 0 converts a.jpg for a process that died; slot 1 is busy with a live one.
        plant(dir.path(), 0, 77, "web1", "a.jpg");
        plant(dir.path(), 1, 78, "web1", "b.jpg");
        let host = FakeHost(vec![78]);
        assert!(matches!(
            get_on(dir.path(), 2, "b.jpg", &host),
            Acquired::AlreadyConverting
        ));
        match get_on(dir.path(), 2, "a.jpg", &host) {
            Acquired::Slot(s) => {
                assert_eq!(s.path(), slots_dir(dir.path()).join("0.lock"));
                assert_eq!(s.took_over().unwrap().1, "process 77 no longer exists");
                let h = read_holder(s.path()).unwrap();
                assert_eq!((h.pid, h.path.as_deref()), (1000, Some("a.jpg")));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn slots_of_another_host_are_trusted_until_stale() {
        let dir = tempfile::tempdir().unwrap();
        plant(dir.path(), 0, 77, "web2", "a.jpg");
        let host = FakeHost(vec![]);
        assert!(matches!(
            get_on(dir.path(), 1, "a.jpg", &host),
            Acquired::AlreadyConverting
        ));
        assert!(matches!(get_on(dir.path(), 1, "b.jpg", &host), Acquired::Busy));
    }

    #[test]
    fn the_slots_directory_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        assert!(matches!(get(&state, 1, "a.jpg", SystemTime::now()), Acquired::Slot(_)));
        assert!(slots_dir(&state).is_dir());
    }
}
