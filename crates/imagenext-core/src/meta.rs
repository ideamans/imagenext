//! The record store (optional, `records = "auto"`): for every original, its full
//! fingerprint, what became of each format and the codec's notes. LMDB under
//! `<state_dir>/records/`. The files (variants and marks with the
//! original's time) are enough to serve; the records add precision, a lookup
//! instead of a `stat`, and fast totals.
//!
//! * Many processes read at once without locks (Apache children, nginx
//!   workers); only the worker writes.
//! * Readers open it read-only and never create it: a web server user cannot
//!   leave files owned by itself in the cache. They still need write access to
//!   `lock.mdb` (LMDB's reader table).
//! * Not on network file systems (checked by `fsinfo`).
//! * Open it after `fork()`, never before (an LMDB environment must not cross a fork).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use heed::types::{Bytes, Str};
use heed::{Database, Env, EnvFlags, EnvOpenOptions, WithoutTls};
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::error::{Error, Result};
use crate::fingerprint::FileStat;
use crate::layout::RelPath;
use crate::perms::{create_dir_all, Perms};
use crate::Format;

/// Version of the record layout; a store with another version must be reset.
pub const LAYOUT_VERSION: &str = "1";

/// What became of one output format for one original.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Outcome {
    /// The variant is on disk and is served.
    Adopted { size: u64 },
    /// Encoded, but not enough smaller than the original: the original is served.
    Rejected { size: u64 },
    /// The codec refused the input (e.g. GIF to AVIF, HDR PNG): the original is served.
    Unsupported { reason: String },
    /// Conversion failed (corrupt input, too large, ...): the original is served.
    Failed { reason: String },
}

impl Outcome {
    pub fn adopted_size(&self) -> Option<u64> {
        match self {
            Outcome::Adopted { size } => Some(*size),
            _ => None,
        }
    }
}

/// Everything known about one original.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// The original when it was converted.
    pub source: FileStat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webp: Option<Outcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avif: Option<Outcome>,
    /// Unix time of the conversion.
    pub converted_at: i64,
    /// Notes from the codec (orientation applied, profile dropped, ...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// SHA-256 (lowercase hex) of the conversion settings and the original
    /// that was converted. When an original comes back with another time or
    /// inode but the same size and digest (a deploy that rewrote every file),
    /// its variants are re-stamped instead of converted again. Absent in
    /// older records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

impl Record {
    pub fn outcome(&self, f: Format) -> Option<&Outcome> {
        match f {
            Format::Webp => self.webp.as_ref(),
            Format::Avif => self.avif.as_ref(),
        }
    }

    pub fn set_outcome(&mut self, f: Format, o: Outcome) {
        match f {
            Format::Webp => self.webp = Some(o),
            Format::Avif => self.avif = Some(o),
        }
    }
}

/// Read access, abstracted so the serve decision can be tested without LMDB.
pub trait MetaRead {
    fn get(&self, rel: &RelPath) -> Result<Option<Record>>;
}

impl MetaRead for std::collections::HashMap<RelPath, Record> {
    fn get(&self, rel: &RelPath) -> Result<Option<Record>> {
        Ok(std::collections::HashMap::get(self, rel).cloned())
    }
}

/// The LMDB store. Cheap to clone; open it once per process.
#[derive(Clone)]
pub struct MetaStore {
    env: Arc<Env<WithoutTls>>,
    records: Database<Str, Bytes>,
    info: Database<Str, Str>,
    writable: bool,
    /// Serializes `resize(0)` (after another process grew the map) against
    /// this process's read transactions.
    resize_lock: Arc<std::sync::RwLock<()>>,
}

const MIB: usize = 1024 * 1024;

/// `<state_dir>/records`
pub fn records_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("records")
}

/// LMDB opens its files by path and follows links: a link (or a hard link) planted in `records/`
/// (`lock.mdb -> /etc/shadow`) would have a run as root write its lock table into the target. Refuse such a
/// store (callers fall back to the files).
fn check_store_files(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        for (p, is_dir) in [
            (dir.to_path_buf(), true),
            (dir.join("data.mdb"), false),
            (dir.join("lock.mdb"), false),
        ] {
            let md = match std::fs::symlink_metadata(&p) {
                Ok(md) => md,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(Error::io(&p, e)),
            };
            let ok = if is_dir {
                md.is_dir()
            } else {
                md.is_file() && md.nlink() == 1
            };
            if !ok {
                return Err(Error::Meta(format!(
                    "{}: not a plain {} (a link?): records not opened",
                    p.display(),
                    if is_dir { "directory" } else { "file" }
                )));
            }
        }
    }
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

impl MetaStore {
    fn options(config: &Config) -> EnvOpenOptions<WithoutTls> {
        let mut o = EnvOpenOptions::new().read_txn_without_tls();
        o.map_size(config.records_map_size_mb * MIB)
            .max_readers(config.records_max_readers)
            .max_dbs(4);
        o
    }

    /// Opens (creating if needed) for writing. Records the conversion hash and
    /// layout version on first use.
    pub fn open_rw(config: &Config) -> Result<MetaStore> {
        let dir = records_dir(&config.state_dir);
        let perms = Perms::state(config)?;
        create_dir_all(&dir, &perms)?;
        check_store_files(&dir)?;
        // The state is 0660, LMDB creates its files with its own mode. Fixed through a descriptor (never following
        // a link) and *before* the environment is opened: closing any descriptor of a file drops this process's
        // POSIX locks on it, which LMDB holds on its files once open.
        for f in ["data.mdb", "lock.mdb"] {
            let p = dir.join(f);
            let _ = crate::perms::create_file_nofollow(&p);
            let _ = crate::perms::fix(&p, &perms, false);
        }
        // SAFETY: one environment per path per process is the caller's contract
        // (see the module docs); the files are not modified by other means.
        let env = unsafe { Self::options(config).open(&dir)? };
        let mut wtxn = env.write_txn()?;
        let records = env.create_database(&mut wtxn, Some("records"))?;
        let info: Database<Str, Str> = env.create_database(&mut wtxn, Some("info"))?;
        if info.get(&wtxn, "layout")?.is_none() {
            info.put(&mut wtxn, "layout", LAYOUT_VERSION)?;
            info.put(&mut wtxn, "conversion", &config.conversion_hash())?;
        }
        wtxn.commit()?;
        Ok(MetaStore {
            env: Arc::new(env),
            records,
            info,
            writable: true,
            resize_lock: Default::default(),
        })
    }

    /// Opens an existing store read-only. `Ok(None)` when nothing has been
    /// converted yet.
    pub fn open_ro(config: &Config) -> Result<Option<MetaStore>> {
        let dir = records_dir(&config.state_dir);
        if !dir.join("data.mdb").exists() {
            return Ok(None);
        }
        check_store_files(&dir)?;
        let mut o = Self::options(config);
        // SAFETY: as in open_rw; READ_ONLY never writes the data file.
        let env = unsafe {
            o.flags(EnvFlags::READ_ONLY);
            o.open(&dir)?
        };
        let rtxn = env.read_txn()?;
        let records = env.open_database(&rtxn, Some("records"))?;
        let info = env.open_database(&rtxn, Some("info"))?;
        // LMDB: a handle opened in a transaction stays valid for other
        // transactions only if that transaction commits (an abort closes it,
        // and readers then fail with EINVAL once the slot is reused).
        rtxn.commit()?;
        match (records, info) {
            (Some(records), Some(info)) => Ok(Some(MetaStore {
                env: Arc::new(env),
                records,
                info,
                writable: false,
                resize_lock: Default::default(),
            })),
            _ => Ok(None),
        }
    }

    /// The conversion hash and layout version the store was built with.
    pub fn built_with(&self) -> Result<(Option<String>, Option<String>)> {
        let rtxn = self.env.read_txn()?;
        Ok((
            self.info.get(&rtxn, "conversion")?.map(String::from),
            self.info.get(&rtxn, "layout")?.map(String::from),
        ))
    }

    /// `Some(explanation)` when the cache was built with other settings or an
    /// older layout and should be reset (`imagenext reset`).
    pub fn stale_reason(&self, config: &Config) -> Result<Option<String>> {
        let (conv, layout) = self.built_with()?;
        if layout.as_deref() != Some(LAYOUT_VERSION) {
            return Ok(Some(format!(
                "cache layout {} differs from {LAYOUT_VERSION}",
                layout.unwrap_or_else(|| "?".into())
            )));
        }
        let now = config.conversion_hash();
        if conv.as_deref() != Some(now.as_str()) {
            return Ok(Some(format!(
                "cache was built with other conversion settings ({} != {now}); run `imagenext-batch reset`",
                conv.unwrap_or_else(|| "?".into())
            )));
        }
        Ok(None)
    }

    fn get_raw(&self, rel: &RelPath) -> heed::Result<Option<Record>> {
        let rtxn = self.env.read_txn()?;
        match self.records.get(&rtxn, rel.as_str())? {
            None => Ok(None),
            // A record we cannot read is treated as absent: the file is converted again.
            Some(b) => Ok(serde_json::from_slice(b).ok()),
        }
    }

    pub fn put(&self, rel: &RelPath, record: &Record) -> Result<()> {
        self.ensure_writable()?;
        let bytes = serde_json::to_vec(record).expect("record serializes");
        self.write(|db, wtxn| db.put(wtxn, rel.as_str(), &bytes).map(|_| ()))
    }

    pub fn delete(&self, rel: &RelPath) -> Result<bool> {
        self.ensure_writable()?;
        let mut deleted = false;
        self.write(|db, wtxn| {
            deleted = db.delete(wtxn, rel.as_str())?;
            Ok(())
        })?;
        Ok(deleted)
    }

    /// Every key in the store (for pruning originals that are gone).
    pub fn keys(&self) -> Result<Vec<String>> {
        let rtxn = self.env.read_txn()?;
        let mut v = Vec::new();
        for item in self.records.iter(&rtxn)? {
            v.push(item?.0.to_string());
        }
        Ok(v)
    }

    pub fn len(&self) -> Result<u64> {
        let rtxn = self.env.read_txn()?;
        Ok(self.records.len(&rtxn)?)
    }

    pub fn is_empty(&self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

    fn ensure_writable(&self) -> Result<()> {
        if self.writable {
            Ok(())
        } else {
            Err(Error::Meta("store was opened read-only".into()))
        }
    }

    /// Runs a write transaction, growing the map when it is full.
    fn write(&self, mut f: impl FnMut(&Database<Str, Bytes>, &mut heed::RwTxn) -> heed::Result<()>) -> Result<()> {
        for _ in 0..8 {
            let mut wtxn = self.env.write_txn()?;
            match f(&self.records, &mut wtxn).and_then(|_| wtxn.commit()) {
                Ok(()) => return Ok(()),
                Err(heed::Error::Mdb(heed::MdbError::MapFull)) => {
                    let size = self.env.info().map_size * 2;
                    // SAFETY: the failed transaction was dropped; no transaction is open
                    // in this process while the worker writes (single writer).
                    unsafe { self.env.resize(size)? };
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err(Error::Meta("map could not be grown".into()))
    }
}

impl MetaStore {
    fn adopt_map_size(&self) -> Result<()> {
        let _resizing = self.resize_lock.write().unwrap_or_else(|e| e.into_inner());
        // SAFETY: the write lock guarantees no read transaction of this store is
        // open in this process; 0 adopts the size recorded in the file.
        unsafe { self.env.resize(0)? };
        Ok(())
    }
}

impl MetaRead for MetaStore {
    fn get(&self, rel: &RelPath) -> Result<Option<Record>> {
        for _ in 0..4 {
            let attempt = {
                let _reading = self.resize_lock.read().unwrap_or_else(|e| e.into_inner());
                self.get_raw(rel)
            };
            match attempt {
                // Another process grew the map since this one opened it: adopt
                // the new size (no transaction may be open meanwhile, hence the lock).
                Err(heed::Error::Mdb(heed::MdbError::MapResized)) => {
                    self.adopt_map_size()?;
                }
                other => return Ok(other?),
            }
        }
        Err(Error::Meta("map kept growing during the read".into()))
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn links_in_records_are_refused() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("records");
        std::fs::create_dir(&dir).unwrap();
        assert!(check_store_files(&dir).is_ok(), "nothing yet");
        let victim = t.path().join("shadow");
        std::fs::write(&victim, b"secret").unwrap();
        std::os::unix::fs::symlink(&victim, dir.join("lock.mdb")).unwrap();
        assert!(check_store_files(&dir).is_err());
        std::fs::remove_file(dir.join("lock.mdb")).unwrap();
        std::fs::hard_link(&victim, dir.join("data.mdb")).unwrap();
        assert!(check_store_files(&dir).is_err());
        std::fs::remove_file(dir.join("data.mdb")).unwrap();
        std::fs::write(dir.join("data.mdb"), b"").unwrap();
        assert!(check_store_files(&dir).is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(dir: &Path) -> Config {
        let text = format!(
            "root = \"{}\"\nstate_dir = \"{}\"\nrecords_map_size_mb = 1\n",
            dir.join("root").display(),
            dir.join("state").display()
        );
        Config::parse(
            crate::config::Form::Batch,
            &text,
            dir,
            &crate::platform::Platform::for_os(crate::platform::Os::Linux),
        )
        .unwrap()
    }

    fn record(size: u64) -> Record {
        Record {
            source: FileStat {
                size,
                mtime: 1,
                mtime_nsec: 0,
                inode: None,
                device: None,
            },
            webp: Some(Outcome::Adopted { size: size / 2 }),
            avif: Some(Outcome::Unsupported { reason: "GIF".into() }),
            converted_at: 0,
            notes: vec![],
            digest: None,
        }
    }

    #[test]
    fn round_trip_and_readers() {
        let dir = tempfile::tempdir().unwrap();
        let c = config(dir.path());
        assert!(MetaStore::open_ro(&c).unwrap().is_none(), "nothing to read yet");
        let rw = MetaStore::open_rw(&c).unwrap();
        let rel = RelPath::parse("img/a.jpg").unwrap();
        rw.put(&rel, &record(1000)).unwrap();
        assert_eq!(rw.get(&rel).unwrap(), Some(record(1000)));
        assert_eq!(rw.keys().unwrap(), vec!["img/a.jpg".to_string()]);
        assert_eq!(rw.stale_reason(&c).unwrap(), None);
        assert!(rw.delete(&rel).unwrap());
        assert_eq!(rw.get(&rel).unwrap(), None);
    }

    #[test]
    fn grows_past_the_initial_map() {
        let dir = tempfile::tempdir().unwrap();
        let c = config(dir.path()); // 1 MiB map
        let rw = MetaStore::open_rw(&c).unwrap();
        // ~4 KB per record: 600 records need well over the 1 MiB start.
        let big = Record {
            notes: vec!["x".repeat(4000)],
            ..record(1)
        };
        for i in 0..600 {
            rw.put(&RelPath::parse(&format!("dir/{i:06}/photo.jpg")).unwrap(), &big)
                .unwrap();
        }
        assert_eq!(rw.len().unwrap(), 600);
        assert!(rw.env.info().map_size > MIB);
    }

    #[test]
    fn detects_changed_settings() {
        let dir = tempfile::tempdir().unwrap();
        let c = config(dir.path());
        let rw = MetaStore::open_rw(&c).unwrap();
        let mut other = c.clone();
        other.webp.quality = 50.0;
        assert!(rw
            .stale_reason(&other)
            .unwrap()
            .unwrap()
            .contains("imagenext-batch reset"));
    }

    #[test]
    fn readers_read_what_the_writer_left_and_cannot_write() {
        // heed allows one environment per path and process: the reader is opened
        // after the writer is gone, as in a web server process.
        let dir = tempfile::tempdir().unwrap();
        let c = config(dir.path());
        let rel = RelPath::parse("a.jpg").unwrap();
        {
            let rw = MetaStore::open_rw(&c).unwrap();
            assert!(rw.is_empty().unwrap());
            rw.put(&rel, &record(10)).unwrap();
        }
        let ro = MetaStore::open_ro(&c).unwrap().expect("the store exists now");
        assert_eq!(MetaRead::get(&ro, &rel).unwrap(), Some(record(10)));
        assert!(!ro.is_empty().unwrap());
        assert!(matches!(ro.put(&rel, &record(1)), Err(Error::Meta(m)) if m.contains("read-only")));
        assert!(ro.delete(&rel).is_err());
        assert_eq!(ro.stale_reason(&c).unwrap(), None);
    }

    #[test]
    fn unreadable_records_count_as_absent() {
        let dir = tempfile::tempdir().unwrap();
        let c = config(dir.path());
        let rw = MetaStore::open_rw(&c).unwrap();
        for (key, bytes) in [("a.jpg", &b"not json"[..]), ("b.jpg", br#"{"source":1}"#)] {
            rw.write(|db, wtxn| db.put(wtxn, key, bytes)).unwrap();
            assert_eq!(
                MetaRead::get(&rw, &RelPath::parse(key).unwrap()).unwrap(),
                None,
                "{key}"
            );
        }
        assert_eq!(rw.len().unwrap(), 2, "kept until pruned or replaced");
        assert!(!rw.delete(&RelPath::parse("c.jpg").unwrap()).unwrap());
    }

    #[test]
    fn the_record_format_is_part_of_the_layout() {
        // Every package sharing a cache reads these bytes: changing them needs a new LAYOUT_VERSION.
        let mut r = Record {
            source: FileStat {
                size: 7,
                mtime: 2,
                mtime_nsec: 3,
                inode: Some(4),
                device: Some(5),
            },
            webp: None,
            avif: None,
            converted_at: 6,
            notes: vec!["IccKept".into()],
            digest: None,
        };
        r.set_outcome(Format::Webp, Outcome::Adopted { size: 1 });
        r.set_outcome(Format::Avif, Outcome::Rejected { size: 9 });
        let json = serde_json::to_string(&r).unwrap();
        assert_eq!(
            json,
            r#"{"source":{"size":7,"mtime":2,"mtime_nsec":3,"inode":4,"device":5},"webp":{"result":"adopted","size":1},"avif":{"result":"rejected","size":9},"converted_at":6,"notes":["IccKept"]}"#
        );
        assert_eq!(serde_json::from_str::<Record>(&json).unwrap(), r);
        assert_eq!(r.outcome(Format::Webp).and_then(Outcome::adopted_size), Some(1));
        assert_eq!(r.outcome(Format::Avif).and_then(Outcome::adopted_size), None);
        let failed: Outcome = serde_json::from_str(r#"{"result":"failed","reason":"x"}"#).unwrap();
        assert_eq!(failed, Outcome::Failed { reason: "x".into() });
        let mut map = std::collections::HashMap::new();
        map.insert(RelPath::parse("a.jpg").unwrap(), r.clone());
        assert_eq!(MetaRead::get(&map, &RelPath::parse("a.jpg").unwrap()).unwrap(), Some(r));
    }
}
