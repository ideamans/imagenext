//! # imagenext-worker
//!
//! Turns originals into adopted WebP / AVIF variants and keeps the cache
//! consistent with the source tree.
//!
//! * [`Worker::convert`] one original (skips it when it is fresh).
//! * [`Worker::convert_now`] one original after a response: within the `jobs`
//!   slots, never twice at once, nothing when busy or when disk space is low.
//! * [`Worker::batch`] walks the whole root under the site's `worker.lock`,
//!   then prunes what disappeared ([`lock_site`] + [`Worker::batch_locked`] for
//!   imagenext-watch, which holds the lock while it runs).
//! * [`reset`] removes the variants, marks, settings and records.
//!
//! Files first, records on top: every format leaves a file with the
//! original's modification time, the variant or an empty mark
//! (`a.jpg.avif.none`), written atomically (temporary file with its mode and
//! group set, then rename) and only if the original did not change during
//! the conversion. The record (LMDB, in `state_dir`) is written afterwards
//! when the store is available; a failed record write undoes nothing.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use imagenext_codec as codec;
use imagenext_core::attempts;
use imagenext_core::config::{AvifPreset, IccPolicy, Policy};
use imagenext_core::disk::DiskGuard;
use imagenext_core::layout::MARK_SUFFIX;
use imagenext_core::lock::{self, Holder, TryLock};
use imagenext_core::log::{events, Event};
use imagenext_core::perms::{self, create_dir_all, is_temp_name, write_atomic, AtomicWrite, Perms};
use imagenext_core::settings::{self, SettingsState};
use imagenext_core::slots::{self, Acquired};
use imagenext_core::{
    fsinfo, Config, FileStat, Format, Logger, MetaRead, MetaStore, Outcome, Record, Records, RelPath, Scope,
};

pub use imagenext_core::{exit, Error, Result};

/// What [`Worker::convert`] did with one original.
#[derive(Debug, Clone, PartialEq)]
pub enum Converted {
    /// Converted now; what was written (as a record, also when the store is not used).
    Done(Record),
    /// Already fresh: nothing to do.
    Fresh,
    /// [`Worker::convert_now`]: every slot is busy; nothing was converted.
    Busy,
    /// [`Worker::convert_now`]: another process is converting this original.
    AlreadyConverting,
    /// Free space is below `min_free`: nothing was converted (`disk.low` was logged once).
    DiskLow,
    /// Not in scope (extension, exclude, hidden, cache, state).
    OutOfScope,
    /// The original does not exist (any record and variants were removed).
    Missing,
    /// The original changed while it was converted: nothing was recorded; it
    /// will be converted on the next request or run (`convert.changed`).
    ChangedDuringConversion,
}

/// Counts of a [`Worker::batch`] run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub converted: u64,
    pub fresh: u64,
    pub adopted: u64,
    pub rejected: u64,
    pub unsupported: u64,
    pub failed: u64,
    pub missing: u64,
    pub pruned: u64,
    pub bytes_before: u64,
    pub bytes_after: u64,
    /// Stopped by the time limit before finishing; run again to continue (exit code 4).
    pub incomplete: bool,
    /// Stopped because free space fell below `min_free`.
    pub disk_low: bool,
    pub errors: Vec<String>,
}

impl Summary {
    fn add(&mut self, c: &Converted) {
        match c {
            Converted::Done(r) => {
                self.converted += 1;
                for o in [&r.webp, &r.avif].into_iter().flatten() {
                    match o {
                        Outcome::Adopted { .. } => self.adopted += 1,
                        Outcome::Rejected { .. } => self.rejected += 1,
                        Outcome::Unsupported { .. } => self.unsupported += 1,
                        Outcome::Failed { .. } => self.failed += 1,
                    }
                }
                let best = [&r.webp, &r.avif]
                    .into_iter()
                    .flatten()
                    .filter_map(Outcome::adopted_size)
                    .min()
                    .unwrap_or(r.source.size);
                self.bytes_before += r.source.size;
                self.bytes_after += best;
            }
            Converted::Fresh => self.fresh += 1,
            Converted::Missing => self.missing += 1,
            Converted::DiskLow => self.disk_low = true,
            Converted::OutOfScope
            | Converted::ChangedDuringConversion
            | Converted::Busy
            | Converted::AlreadyConverting => {}
        }
    }

    /// The exit code of `imagenext-batch run` for this summary: 4 when
    /// stopped at `--max-time`, otherwise 0 (individual images that could not
    /// be converted are not errors).
    pub fn exit_code(&self) -> i32 {
        if self.incomplete {
            exit::INCOMPLETE
        } else {
            exit::OK
        }
    }
}

/// Options of a run.
#[derive(Debug, Clone, Copy)]
pub struct RunOptions {
    /// Stop starting new conversions after this long (`--max-time`).
    pub max_duration: Option<Duration>,
    /// `trigger` of `run.start` / `run.summary`: `run`, `start`, `schedule`,
    /// `overflow`, `burst`.
    pub trigger: &'static str,
}

impl Default for RunOptions {
    fn default() -> Self {
        RunOptions {
            max_duration: None,
            trigger: "run",
        }
    }
}

/// The site's `<state_dir>/worker.lock`, held by `imagenext-batch run` and by
/// imagenext-watch while it runs. Released on drop.
#[derive(Debug)]
pub struct WorkerLock(lock::Lock);

impl WorkerLock {
    pub fn path(&self) -> &Path {
        self.0.path()
    }
}

pub fn worker_lock_path(config: &Config) -> PathBuf {
    config.state_dir.join("worker.lock")
}

/// Takes the site's `worker.lock`. [`Error::Locked`] (exit code 3) when
/// another run or imagenext-watch holds it; a stale lock is taken over and
/// `lock.stale` logged.
pub fn lock_site(config: &Config, log: &Logger) -> Result<WorkerLock> {
    let perms = Perms::state(config)?;
    create_dir_all(&config.state_dir, &perms)?;
    let path = worker_lock_path(config);
    match lock::try_lock(&path, None, &perms, SystemTime::now())? {
        TryLock::Acquired(l) => {
            if let Some((h, why)) = l.took_over() {
                log_stale(log, &path, h, why);
            }
            Ok(WorkerLock(l))
        }
        TryLock::Held(h) => Err(Error::Locked {
            path: path.display().to_string(),
            holder: h.describe(),
        }),
    }
}

fn log_stale(log: &Logger, path: &Path, h: &Holder, why: &str) {
    log.emit(
        Event::warn(events::LOCK_STALE)
            .field("lock", path.display().to_string())
            .field("holder", h.describe())
            .text(format!("took over {} ({why})", path.display())),
    );
}

/// Encodes one original into one format: the codec by default
/// ([`CodecEncoder`]); tests give the worker a fake with
/// [`Worker::with_encoder`] to drive every outcome without real images.
pub trait Encoder: Send + Sync {
    fn encode(&self, config: &Config, format: Format, data: &[u8]) -> codec::Result<codec::Output>;
}

/// The real encoder: imagenext-codec with the settings of the configuration.
#[derive(Debug, Default, Clone, Copy)]
pub struct CodecEncoder;

impl Encoder for CodecEncoder {
    fn encode(&self, c: &Config, f: Format, data: &[u8]) -> codec::Result<codec::Output> {
        let opts = codec::Options {
            limits: codec::Limits {
                max_pixels: c.max_pixels,
                max_frames: c.max_frames,
            },
            multithread: true,
            avif_jobs: c.avif.threads,
            icc: match c.icc {
                IccPolicy::Keep => codec::IccPolicy::Keep,
                IccPolicy::ConvertToSrgb => codec::IccPolicy::ConvertToSrgb,
            },
        };
        match f {
            Format::Webp => {
                let png = codec::Format::detect(data) == Some(codec::Format::Png);
                let mode = if png && c.webp.lossless_png {
                    codec::webp::Mode::Lossless
                } else {
                    codec::webp::Mode::Lossy {
                        quality: c.webp.quality,
                    }
                };
                codec::to_webp(data, mode, &opts)
            }
            Format::Avif => {
                let preset = match c.avif.preset {
                    AvifPreset::Balanced => codec::avif::Preset::Balanced,
                    AvifPreset::Compact => codec::avif::Preset::Compact,
                    AvifPreset::Fast => codec::avif::Preset::Fast,
                };
                codec::to_avif(data, preset, c.avif.quality, &opts)
            }
        }
    }
}

/// The worker for one configuration. Open one per process.
pub struct Worker {
    encoder: Box<dyn Encoder>,
    config: Config,
    meta: Option<MetaStore>,
    meta_error: Option<String>,
    scope: Scope,
    root_canonical: PathBuf,
    log: Logger,
    disk: DiskGuard,
    cache_perms: Perms,
    state_perms: Perms,
    settings: SettingsState,
    restamped: AtomicU64,
    rewritten: AtomicU64,
}

impl Worker {
    /// [`Worker::open_with_log`] without logging.
    pub fn open(config: Config) -> Result<Worker> {
        Worker::open_with_log(config, Logger::null())
    }

    /// Opens the worker:
    ///
    /// * refuses network file systems for `cache_dir` and `state_dir`;
    /// * checks `<state_dir>/settings`: [`Error::StateMismatch`] for another
    ///   cache directory, [`Error::CacheLayout`] for an unknown layout (both
    ///   logged, exit code 2); writes it when missing; logs `config.stale`
    ///   when the conversion settings changed ([`Worker::stale_reason`]);
    /// * creates `cache_dir` (`dir_mode`, `group`) and `state_dir` (`2770`);
    /// * opens the records when `records = "auto"`; when they cannot be opened
    ///   it goes on with the files and logs `store.error`
    ///   ([`Worker::records_unavailable`]).
    ///
    /// The `config.stale` message tells the reader to run `imagenext-batch
    /// reset`: for programs that leave the reset to the administrator. Programs
    /// that reset by themselves open with [`Worker::open_rebuilding`].
    pub fn open_with_log(config: Config, log: Logger) -> Result<Worker> {
        Worker::open_inner(config, log, false)
    }

    /// [`Worker::open_with_log`] for a program that resets a stale cache itself
    /// (imagenext-watch, imagenext-convert, imagenext-server): `config.stale`
    /// says the cache is being rebuilt instead of asking for a reset. The caller
    /// still does the reset when [`Worker::stale_reason`] is `Some`.
    pub fn open_rebuilding(config: Config, log: Logger) -> Result<Worker> {
        Worker::open_inner(config, log, true)
    }

    fn open_inner(config: Config, log: Logger, rebuilds: bool) -> Result<Worker> {
        let logged = |e: Error| {
            if let Some(ev) = e.event() {
                log.emit(Event::error(ev).err(&e));
            }
            e
        };
        fsinfo::check_local(&config.cache_dir)?;
        fsinfo::check_local(&config.state_dir)?;
        let root_canonical = config
            .root
            .canonicalize()
            .map_err(|e| Error::Config(format!("root {}: {e}", config.root.display())))?;
        let cache_perms = Perms::cache(&config)?;
        let state_perms = Perms::state(&config)?;
        let state = settings::check(&config).map_err(logged)?;
        create_dir_all(&config.state_dir, &state_perms).map_err(logged)?;
        create_dir_all(&config.cache_dir, &cache_perms).map_err(logged)?;
        let state = match state {
            SettingsState::Missing => {
                settings::write(&config).map_err(logged)?;
                SettingsState::Current
            }
            other => other,
        };
        let why = if rebuilds {
            state
                .stale_detail()
                .map(|d| format!("{d}; resetting the cache and converting again"))
        } else {
            state.stale_reason()
        };
        if let Some(why) = why {
            log.emit(Event::warn(events::CONFIG_STALE).text(why.clone()).field("reason", why));
        }
        let (meta, meta_error) = match config.records {
            Records::Off => (None, None),
            Records::Auto => match MetaStore::open_rw(&config) {
                Ok(m) => (Some(m), None),
                Err(e) => {
                    log.emit(Event::error(events::STORE_ERROR).err(&e));
                    (None, Some(e.to_string()))
                }
            },
        };
        Ok(Worker {
            encoder: Box::new(CodecEncoder),
            scope: Scope::new(&config),
            disk: DiskGuard::new(&config),
            config,
            meta,
            meta_error,
            root_canonical,
            log,
            cache_perms,
            state_perms,
            settings: state,
            restamped: AtomicU64::new(0),
            rewritten: AtomicU64::new(0),
        })
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Replaces the encoder ([`CodecEncoder`] by default). For tests and
    /// embedders; everything else (scope, files, marks, records) is unchanged.
    pub fn with_encoder(mut self, encoder: impl Encoder + 'static) -> Worker {
        self.encoder = Box::new(encoder);
        self
    }

    pub fn logger(&self) -> &Logger {
        &self.log
    }

    /// The free-space guard (`min_free`), shared with the caller's checks
    /// (watch: once a minute while idle).
    pub fn disk(&self) -> &DiskGuard {
        &self.disk
    }

    /// Replaces the free-space guard (tests).
    pub fn set_disk_guard(&mut self, g: DiskGuard) {
        self.disk = g;
    }

    /// The record store, when it is used.
    pub fn meta(&self) -> Option<&MetaStore> {
        self.meta.as_ref()
    }

    /// Why the records are not used although `records = "auto"`.
    pub fn records_unavailable(&self) -> Option<&str> {
        self.meta_error.as_deref()
    }

    /// Why the cache should be reset (built with other conversion settings),
    /// as found when the worker was opened.
    pub fn stale_reason(&self) -> Option<String> {
        self.settings.stale_reason()
    }

    /// True when every wanted format has a current variant or mark (files),
    /// or a complete record that matches (records).
    fn is_fresh(&self, rel: &RelPath, now: &FileStat) -> bool {
        let wanted = self.config.wanted_formats();
        if let Some(meta) = &self.meta {
            if let Ok(Some(r)) = meta.get(rel) {
                return wanted.iter().all(|&f| r.outcome(f).is_some())
                    && now.matches(&r.source, self.config.compare_inode)
                    && self.files_fresh(rel, now);
            }
        }
        self.files_fresh(rel, now)
    }

    fn files_fresh(&self, rel: &RelPath, now: &FileStat) -> bool {
        let cache = &self.config.cache_dir;
        self.config.wanted_formats().iter().all(|&f| {
            [rel.variant_path(cache, f), rel.mark_path(cache, f)]
                .iter()
                .any(|p| FileStat::of(p).is_some_and(|s| s.same_time(now)))
        })
    }

    /// Converts one original after a response: checks free space, takes one
    /// of the `jobs` slots, or does nothing when they are busy or this
    /// original is already being converted.
    ///
    /// An original that a deploy only rewrote (same contents, another time) is
    /// re-stamped first, without a slot: hashing it costs a read, not a
    /// conversion, and a page's worth of images must not wait for one slot each.
    pub fn convert_now(&self, rel: &RelPath) -> Result<Converted> {
        if !self.scope.contains(rel) {
            return Ok(Converted::OutOfScope);
        }
        let source = rel.source_path(&self.config.root);
        if let Some(before) = FileStat::of(&source) {
            if self.is_fresh(rel, &before) {
                self.fix_permissions(rel);
                return Ok(Converted::Fresh);
            }
            if slots::looks_rewritten(&self.config, rel, &before) {
                self.rewritten.fetch_add(1, Ordering::Relaxed);
            }
            if self.restamp_if_unchanged(rel, &source, &before)? {
                self.fix_permissions(rel);
                return Ok(Converted::Fresh);
            }
        }
        if !self.disk.check(&self.log) {
            return Ok(Converted::DiskLow);
        }
        match slots::acquire(
            &self.config.state_dir,
            self.config.jobs,
            rel,
            &self.state_perms,
            SystemTime::now(),
        )? {
            Acquired::Busy => {
                self.log.emit(Event::debug(events::CONVERT_BUSY).path(rel));
                Ok(Converted::Busy)
            }
            Acquired::AlreadyConverting => Ok(Converted::AlreadyConverting),
            Acquired::Slot(slot) => {
                if let Some((h, why)) = slot.took_over() {
                    log_stale(&self.log, slot.path(), h, why);
                }
                self.convert(rel)
            }
        }
    }

    /// Converts one original unless it is fresh. Checks free space before it
    /// starts ([`Converted::DiskLow`]).
    pub fn convert(&self, rel: &RelPath) -> Result<Converted> {
        if !self.scope.contains(rel) {
            return Ok(Converted::OutOfScope);
        }
        let source = rel.source_path(&self.config.root);
        let Some(before) = FileStat::of(&source) else {
            self.remove(rel)?;
            return Ok(Converted::Missing);
        };
        if self.is_fresh(rel, &before) {
            self.fix_permissions(rel);
            return Ok(Converted::Fresh);
        }
        if self.restamp_if_unchanged(rel, &source, &before)? {
            self.fix_permissions(rel);
            return Ok(Converted::Fresh);
        }
        if !self.disk.check(&self.log) {
            return Ok(Converted::DiskLow);
        }
        let mut record = Record {
            source: before,
            webp: None,
            avif: None,
            converted_at: unix_now(),
            notes: Vec::new(),
            digest: None,
        };

        // A symlink may point outside the root: never publish a variant of a
        // file the site did not mean to expose under this path.
        let inside = source
            .canonicalize()
            .map(|c| c.starts_with(&self.root_canonical))
            .unwrap_or(false);
        let data = if !inside {
            Err("the original resolves outside root".to_string())
        } else if let Some(why) = size_out_of_range(before.size, &self.config) {
            Err(why)
        } else {
            std::fs::read(&source).map_err(|e| e.to_string())
        };

        if let Ok(bytes) = &data {
            record.digest = Some(digest(&self.config, bytes));
        }
        // Counted before the encoders run, uncounted when `attempt` is dropped: an image that takes the process down
        // with it (a crash, the out-of-memory killer) is given up after a few deaths instead of retried for ever.
        let attempt = match &record.digest {
            Some(key) => match attempts::begin(&self.config.state_dir, rel, key, &self.state_perms) {
                Ok(a) => Some(a),
                Err(e) => {
                    self.log.emit(Event::error(events::FS_ERROR).path(rel).err(&e));
                    None
                }
            },
            None => None,
        };
        let data = match &attempt {
            Some(a) if a.give_up() => Err(format!(
                "given up: the conversion ended with its process {} times (a crash, or out of memory)",
                a.aborted()
            )),
            _ => data,
        };
        let mut variants: Vec<(Format, Vec<u8>)> = Vec::new();
        let mut timings: Vec<(Format, u128)> = Vec::new();
        for &f in self.config.wanted_formats() {
            let started = Instant::now();
            let outcome = match &data {
                // Outside min_size / max_size: not converted, by choice (not a failure).
                Err(reason) if reason.starts_with(SIZE_REASON) => Outcome::Unsupported { reason: reason.clone() },
                Err(reason) => Outcome::Failed { reason: reason.clone() },
                Ok(bytes) => match self.encode(f, bytes) {
                    Ok(out) => {
                        for n in out.notes {
                            let n = format!("{n:?}");
                            if !record.notes.contains(&n) {
                                record.notes.push(n);
                            }
                        }
                        let size = out.data.len() as u64;
                        let limit = before.size as f64 * (1.0 - self.config.min_saving);
                        if (size as f64) <= limit {
                            variants.push((f, out.data));
                            Outcome::Adopted { size }
                        } else {
                            Outcome::Rejected { size }
                        }
                    }
                    Err(codec::Error::Unsupported(why)) => Outcome::Unsupported { reason: why },
                    Err(e) => Outcome::Failed { reason: e.to_string() },
                },
            };
            timings.push((f, started.elapsed().as_millis()));
            record.set_outcome(f, outcome);
        }

        // `smallest` always keeps the WebP and keeps the AVIF only when it is
        // smaller than the WebP (else it gets a mark), so rules that only test
        // whether a file exists (`gen` rules, PHP's `'serve' => 'direct'`)
        // and try AVIF first serve the same file as the Decider, and clients
        // that accept only WebP still get one. A tie keeps the WebP only.
        let superseded = self.drop_avif_unless_smaller(&mut variants, &mut record);

        // Publish only if the original is still the one we read.
        match FileStat::of(&source) {
            Some(after) if after.matches(&before, true) => {}
            _ => {
                self.log.emit(Event::info(events::CONVERT_CHANGED).path(rel));
                return Ok(Converted::ChangedDuringConversion);
            }
        }
        let cache = &self.config.cache_dir;
        let time = before.modified();
        // Files first: the variant, or a mark, with the original's time.
        let written = (|| -> Result<()> {
            for &f in self.config.wanted_formats() {
                let (variant, mark) = (rel.variant_path(cache, f), rel.mark_path(cache, f));
                match variants.iter().find(|(vf, _)| *vf == f) {
                    Some((_, bytes)) => {
                        self.write_file(rel, &variant, bytes, time)?;
                        perms::remove_file(&mark)?;
                    }
                    None => {
                        self.write_file(rel, &mark, &[], time)?;
                        perms::remove_file(&variant)?;
                    }
                }
            }
            // Formats the policy no longer wants must not be served stale.
            for f in [Format::Webp, Format::Avif] {
                if !self.config.wanted_formats().contains(&f) {
                    perms::remove_file(&rel.variant_path(cache, f))?;
                    perms::remove_file(&rel.mark_path(cache, f))?;
                }
            }
            Ok(())
        })();
        if let Err(e) = written {
            self.log.emit(Event::error(events::FS_ERROR).path(rel).err(&e));
            return Err(e);
        }
        // Then the record. A failure is logged and undoes nothing.
        if let Some(meta) = &self.meta {
            if let Err(e) = meta.put(rel, &record) {
                self.log.emit(Event::error(events::STORE_ERROR).err(&e));
            }
        }
        self.log_outcomes(rel, &record, &timings, superseded);
        Ok(Converted::Done(record))
    }

    /// An original that is not fresh only because a deploy rewrote it (another
    /// time or inode, the same size and contents: a checkout and `rsync -a`
    /// touch every file) keeps its variants: their times are set to the
    /// original's and the record follows, instead of a conversion. Needs a
    /// record with the digest of the original it was made from, and a variant
    /// or mark for every wanted format. Hashing costs a read of the file
    /// (SHA-256: about 2 s for 7,800 images, 520 MB), not a decode and encode.
    fn restamp_if_unchanged(&self, rel: &RelPath, source: &Path, now: &FileStat) -> Result<bool> {
        let Some(meta) = &self.meta else { return Ok(false) };
        let Ok(Some(mut record)) = meta.get(rel) else {
            return Ok(false);
        };
        let Some(want) = record.digest.clone() else {
            return Ok(false);
        };
        let wanted = self.config.wanted_formats();
        if record.source.size != now.size || !wanted.iter().all(|&f| record.outcome(f).is_some()) {
            return Ok(false);
        }
        let cache = &self.config.cache_dir;
        // The file that serves each format now: the variant if adopted, else the mark.
        let mut files = Vec::new();
        for &f in wanted {
            let adopted = matches!(record.outcome(f), Some(Outcome::Adopted { .. }));
            let path = if adopted {
                rel.variant_path(cache, f)
            } else {
                rel.mark_path(cache, f)
            };
            if !path.is_file() {
                return Ok(false);
            }
            files.push(path);
        }
        // Same check as a conversion: never vouch for a file outside the root.
        let inside = source
            .canonicalize()
            .map(|c| c.starts_with(&self.root_canonical))
            .unwrap_or(false);
        if !inside {
            return Ok(false);
        }
        let Ok(bytes) = std::fs::read(source) else {
            return Ok(false);
        };
        if digest(&self.config, &bytes) != want {
            return Ok(false);
        }
        match FileStat::of(source) {
            Some(after) if after.matches(now, true) => {}
            _ => return Ok(false),
        }
        let time = now.modified();
        for path in &files {
            if let Err(e) = set_modified(path, time) {
                self.log.emit(Event::error(events::FS_ERROR).path(rel).err(&e));
                return Err(Error::Io {
                    path: path.display().to_string(),
                    source: e,
                });
            }
        }
        record.source = *now;
        if let Err(e) = meta.put(rel, &record) {
            self.log.emit(Event::error(events::STORE_ERROR).err(&e));
        }
        self.log.emit(Event::debug(events::CONVERT_UNCHANGED).path(rel));
        self.restamped.fetch_add(1, Ordering::Relaxed);
        Ok(true)
    }

    /// How many originals this worker re-stamped instead of converting
    /// (a deploy rewrote them without changing them).
    pub fn restamped(&self) -> u64 {
        self.restamped.load(Ordering::Relaxed)
    }

    /// Whether `convert_now` met an original whose variants or marks carry
    /// another time (re-stamped or not: its own record may lack the digest,
    /// e.g. when the records could not be opened as it was converted, while
    /// the rest of the site can still be re-stamped). Callers then run
    /// [`Worker::restamp_sweep`].
    pub fn met_rewritten(&self) -> bool {
        self.restamped() > 0 || self.rewritten.load(Ordering::Relaxed) > 0
    }

    /// Re-stamps every original whose only change is its time, under
    /// `<state_dir>/restamp.lock`, converting nothing. For the converters the
    /// request-driven forms start (modules, PHP): once one of them finds an
    /// original that a deploy rewrote, the deploy has most likely rewritten them
    /// all, and fixing them one request at a time would serve originals for
    /// hours. `None` when another process holds the lock. Logs `restamp.sweep`.
    pub fn restamp_sweep(&self) -> Result<Option<u64>> {
        create_dir_all(&self.config.state_dir, &self.state_perms)?;
        let path = slots::restamp_lock_path(&self.config.state_dir);
        let _lock = match lock::try_lock(&path, None, &self.state_perms, SystemTime::now())? {
            TryLock::Acquired(l) => {
                if let Some((h, why)) = l.took_over() {
                    log_stale(&self.log, &path, h, why);
                }
                l
            }
            TryLock::Held(_) => return Ok(None),
        };
        let started = Instant::now();
        let mut restamped = 0u64;
        let mut stale = 0u64;
        for rel in self.originals() {
            let source = rel.source_path(&self.config.root);
            let Some(now) = FileStat::of(&source) else { continue };
            if self.is_fresh(&rel, &now) {
                continue;
            }
            match self.restamp_if_unchanged(&rel, &source, &now) {
                Ok(true) => {
                    self.fix_permissions(&rel);
                    restamped += 1;
                }
                Ok(false) => stale += 1,
                // Logged by restamp_if_unchanged; the next request or run tries again.
                Err(_) => stale += 1,
            }
        }
        let ms = started.elapsed().as_millis() as u64;
        self.log.emit(
            Event::info(events::RESTAMP_SWEEP)
                .field("restamped", restamped)
                .field("unconverted", stale)
                .field("ms", ms)
                .text(format!(
                    "re-stamped {restamped} originals a deploy rewrote without changing; {stale} need a conversion ({ms} ms)"
                )),
        );
        Ok(Some(restamped))
    }

    /// With `policy = "smallest"` and both formats adopted, turns the AVIF
    /// into [`Outcome::Rejected`] and drops its bytes unless it is smaller
    /// than the WebP. Returns the format that was dropped (only ever AVIF).
    fn drop_avif_unless_smaller(&self, variants: &mut Vec<(Format, Vec<u8>)>, record: &mut Record) -> Option<Format> {
        if self.config.policy != Policy::Smallest {
            return None;
        }
        let avif = record.avif.as_ref().and_then(Outcome::adopted_size)?;
        let webp = record.webp.as_ref().and_then(Outcome::adopted_size)?;
        if avif < webp {
            return None;
        }
        variants.retain(|(f, _)| *f != Format::Avif);
        record.set_outcome(Format::Avif, Outcome::Rejected { size: avif });
        Some(Format::Avif)
    }

    fn write_file(&self, rel: &RelPath, path: &Path, bytes: &[u8], time: SystemTime) -> Result<()> {
        let dir = path.parent().expect("variant paths have a parent");
        create_dir_all(dir, &self.cache_perms)?;
        let retry = |e: &std::io::Error, wait: Duration| {
            self.log.emit(
                Event::debug(events::CONVERT_RETRY)
                    .path(rel)
                    .err(e)
                    .field("wait_ms", wait.as_millis() as u64),
            )
        };
        write_atomic(
            path,
            AtomicWrite {
                bytes,
                perms: self.cache_perms,
                modified: Some(time),
                on_retry: Some(&retry),
            },
        )
        .inspect_err(|e| {
            if cfg!(windows) {
                self.log.emit(
                    Event::warn(events::CONVERT_FAILED)
                        .path(rel)
                        .err(format!("could not replace: {e}")),
                );
            }
        })
    }

    fn log_outcomes(&self, rel: &RelPath, r: &Record, timings: &[(Format, u128)], superseded: Option<Format>) {
        let before = r.source.size;
        for &(f, ms) in timings {
            let Some(o) = r.outcome(f) else { continue };
            let fmt = f.extension();
            let (ev, outcome, text) = match o {
                Outcome::Adopted { size } | Outcome::Rejected { size } => {
                    let name = if matches!(o, Outcome::Adopted { .. }) {
                        "adopted"
                    } else {
                        "rejected"
                    };
                    let pct = if before > 0 {
                        (*size as f64 - before as f64) / before as f64 * 100.0
                    } else {
                        0.0
                    };
                    let mut t = format!("{rel} {fmt}={name} {before}→{size} ({pct:+.1}%) {ms}ms");
                    let mut ev = Event::info(events::CONVERT_DONE)
                        .field("bytes_before", before)
                        .field("bytes_after", *size);
                    if superseded == Some(f) {
                        let other = match f {
                            Format::Webp => Format::Avif,
                            Format::Avif => Format::Webp,
                        };
                        let reason = format!("larger than the {}", other.extension());
                        t.push_str(&format!(" {reason:?}"));
                        ev = ev.field("reason", reason);
                    }
                    if !r.notes.is_empty() {
                        t.push_str(&format!(" notes={}", r.notes.join(",")));
                    }
                    (ev, name, t)
                }
                Outcome::Unsupported { reason } => (
                    Event::info(events::CONVERT_DONE).field("reason", reason.clone()),
                    "unsupported",
                    format!("{rel} {fmt}=unsupported {reason:?}"),
                ),
                Outcome::Failed { reason } => (
                    Event::warn(events::CONVERT_FAILED).field("error", reason.clone()),
                    "failed",
                    format!("{rel} {fmt}=failed {reason:?}"),
                ),
            };
            let mut ev = ev
                .path(rel)
                .field("format", fmt)
                .field("outcome", outcome)
                .field("ms", ms as u64)
                .text(text);
            if !r.notes.is_empty() {
                ev = ev.field("notes", r.notes.clone());
            }
            self.log.emit(ev);
        }
    }

    /// After a change of `file_mode` / `group`, fixes existing variants and
    /// marks of a fresh original (Unix).
    fn fix_permissions(&self, rel: &RelPath) {
        if cfg!(windows) {
            return;
        }
        for &f in self.config.wanted_formats() {
            for p in [
                rel.variant_path(&self.config.cache_dir, f),
                rel.mark_path(&self.config.cache_dir, f),
            ] {
                if let Err(e) = perms::fix(&p, &self.cache_perms, false) {
                    if e.kind() != std::io::ErrorKind::NotFound {
                        self.log.emit(
                            Event::warn(events::FS_ERROR)
                                .path(rel)
                                .err(format!("{}: {e}", p.display())),
                        );
                    }
                }
            }
        }
    }

    fn encode(&self, f: Format, data: &[u8]) -> codec::Result<codec::Output> {
        self.encoder.encode(&self.config, f, data)
    }

    /// Removes the variants, marks and record of an original. True when
    /// anything was there.
    fn remove(&self, rel: &RelPath) -> Result<bool> {
        let mut any = false;
        for f in [Format::Webp, Format::Avif] {
            for p in [
                rel.variant_path(&self.config.cache_dir, f),
                rel.mark_path(&self.config.cache_dir, f),
            ] {
                any |= perms::remove_file(&p)?;
            }
        }
        if let Some(meta) = &self.meta {
            match meta.delete(rel) {
                Ok(d) => any |= d,
                Err(e) => self.log.emit(Event::error(events::STORE_ERROR).err(&e)),
            }
        }
        Ok(any)
    }

    fn is_gone(&self, rel: &RelPath) -> bool {
        !self.scope.contains(rel) || FileStat::of(&rel.source_path(&self.config.root)).is_none()
    }

    /// Removes what belongs to originals that are gone or out of scope:
    /// variants and marks found in the cache, and records. Logs `prune` for
    /// each. Returns the number of originals cleaned up.
    pub fn prune(&self) -> Result<u64> {
        let mut gone = std::collections::BTreeSet::new();
        let mut found = Vec::new();
        cache_files(&self.config, &self.config.cache_dir, "", &mut found);
        for rel in found {
            if self.is_gone(&rel) {
                gone.insert(rel);
            }
        }
        if let Some(meta) = &self.meta {
            for key in meta.keys()? {
                if let Ok(rel) = RelPath::parse(&key) {
                    if self.is_gone(&rel) {
                        gone.insert(rel);
                    }
                }
            }
        }
        let mut n = 0;
        for rel in gone {
            if self.remove(&rel)? {
                self.log.emit(Event::info(events::PRUNE).path(&rel));
                n += 1;
            }
        }
        Ok(n)
    }

    /// Takes the site's `worker.lock` ([`lock_site`]).
    pub fn lock(&self) -> Result<WorkerLock> {
        lock_site(&self.config, &self.log)
    }

    /// Converts everything under the root that needs it, then prunes, under
    /// the site's `worker.lock` ([`Error::Locked`], exit code 3, when another
    /// run or imagenext-watch holds it).
    pub fn batch(&self, opts: RunOptions) -> Result<Summary> {
        let lock = self.lock()?;
        self.batch_locked(&lock, opts)
    }

    /// [`Worker::batch`] for a caller that already holds the lock
    /// (imagenext-watch's inventories). Logs `run.start` and `run.summary`.
    pub fn batch_locked(&self, _lock: &WorkerLock, opts: RunOptions) -> Result<Summary> {
        let started = Instant::now();
        self.log
            .emit(Event::info(events::RUN_START).field("trigger", opts.trigger));
        let deadline = opts.max_duration.map(|d| started + d);
        let files = self.originals();
        let mut summary = self.run(files, deadline);
        if !summary.incomplete && !summary.disk_low {
            summary.pruned = self.prune()?;
        }
        let s = &summary;
        self.log.emit(
            Event::info(events::RUN_SUMMARY)
                .field("trigger", opts.trigger)
                .field("converted", s.converted)
                .field("fresh", s.fresh)
                .field("adopted", s.adopted)
                .field("rejected", s.rejected)
                .field("unsupported", s.unsupported)
                .field("failed", s.failed)
                .field("pruned", s.pruned)
                .field("bytes_before", s.bytes_before)
                .field("bytes_after", s.bytes_after)
                .field("ms", started.elapsed().as_millis() as u64)
                .field("incomplete", s.incomplete)
                .field("disk_low", s.disk_low)
                .field("errors", s.errors.len() as u64),
        );
        Ok(summary)
    }

    /// Every original in scope under the root, sorted.
    pub fn originals(&self) -> Vec<RelPath> {
        let mut files = Vec::new();
        self.walk(&self.config.root, "", &mut files);
        files.sort();
        files
    }

    /// Converts `rels` with `jobs` threads until done, the deadline, or low
    /// disk space.
    fn run(&self, rels: Vec<RelPath>, deadline: Option<Instant>) -> Summary {
        let next = Mutex::new(rels.into_iter());
        let summary = Mutex::new(Summary::default());
        let stop = AtomicBool::new(false);
        std::thread::scope(|s| {
            for _ in 0..self.config.jobs.max(1) {
                s.spawn(|| loop {
                    if deadline.is_some_and(|d| Instant::now() >= d) {
                        stop.store(true, Ordering::Relaxed);
                    }
                    if stop.load(Ordering::Relaxed) {
                        let more = next.lock().unwrap().len() > 0;
                        let mut sum = summary.lock().unwrap();
                        if more && !sum.disk_low {
                            sum.incomplete = true;
                        }
                        return;
                    }
                    let Some(rel) = next.lock().unwrap().next() else { return };
                    match self.convert(&rel) {
                        Ok(Converted::DiskLow) => {
                            summary.lock().unwrap().add(&Converted::DiskLow);
                            stop.store(true, Ordering::Relaxed);
                        }
                        Ok(c) => summary.lock().unwrap().add(&c),
                        Err(e) => summary.lock().unwrap().errors.push(format!("{rel}: {e}")),
                    }
                });
            }
        });
        summary.into_inner().unwrap()
    }

    /// Collects candidate originals, without following directory symlinks.
    fn walk(&self, dir: &Path, rel_dir: &str, out: &mut Vec<RelPath>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let Some(name) = e.file_name().to_str().map(String::from) else {
                continue;
            };
            let rel = if rel_dir.is_empty() {
                name.clone()
            } else {
                format!("{rel_dir}/{name}")
            };
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if !self.scope.skips_dir(&rel) {
                    self.walk(&e.path(), &rel, out);
                }
            } else if let Ok(r) = RelPath::parse(&rel) {
                if self.scope.contains(&r) {
                    out.push(r);
                }
            }
        }
    }

    /// Counts and savings for `status`, from the records when they are used,
    /// otherwise from the files.
    pub fn stats(&self) -> Result<Stats> {
        stats(&self.config, self.meta.as_ref())
    }
}

/// Counts and savings of a site's cache.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stats {
    /// Originals with an outcome (converted at least once).
    pub originals: u64,
    pub adopted: u64,
    pub rejected: u64,
    pub unsupported: u64,
    pub failed: u64,
    /// Sum of the originals' sizes, and of what is served instead (the
    /// smallest adopted variant, or the original).
    pub bytes_before: u64,
    pub bytes_after: u64,
    /// True when counted from the records (outcomes are exact); false when
    /// from the files (rejected, unsupported and failed are all marks and
    /// counted as `rejected`).
    pub from_records: bool,
}

/// [`Worker::stats`] for callers without a worker (a module's `status`).
pub fn stats(config: &Config, meta: Option<&MetaStore>) -> Result<Stats> {
    let mut s = Stats::default();
    if let Some(meta) = meta {
        s.from_records = true;
        for key in meta.keys()? {
            let Ok(rel) = RelPath::parse(&key) else { continue };
            let Some(r) = meta.get(&rel)? else { continue };
            s.originals += 1;
            for o in [&r.webp, &r.avif].into_iter().flatten() {
                match o {
                    Outcome::Adopted { .. } => s.adopted += 1,
                    Outcome::Rejected { .. } => s.rejected += 1,
                    Outcome::Unsupported { .. } => s.unsupported += 1,
                    Outcome::Failed { .. } => s.failed += 1,
                }
            }
            s.bytes_before += r.source.size;
            s.bytes_after += [&r.webp, &r.avif]
                .into_iter()
                .flatten()
                .filter_map(Outcome::adopted_size)
                .min()
                .unwrap_or(r.source.size);
        }
        return Ok(s);
    }
    let mut found = Vec::new();
    cache_files(config, &config.cache_dir, "", &mut found);
    for rel in found {
        let Some(orig) = FileStat::of(&rel.source_path(&config.root)) else {
            continue;
        };
        s.originals += 1;
        let mut best = orig.size;
        for &f in config.wanted_formats() {
            if let Some(v) = FileStat::of(&rel.variant_path(&config.cache_dir, f)) {
                s.adopted += 1;
                best = best.min(v.size);
            } else if rel.mark_path(&config.cache_dir, f).exists() {
                s.rejected += 1;
            }
        }
        s.bytes_before += orig.size;
        s.bytes_after += best;
    }
    Ok(s)
}

/// What [`reset`] removes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResetPlan {
    pub variants: u64,
    pub marks: u64,
    /// `<state_dir>/settings` and `<state_dir>/records`, where present.
    pub state: Vec<PathBuf>,
    /// The state directory holds `settings` (it is image/next's). `reset`'s
    /// check: refuse when false and the directory is not empty.
    pub has_settings: bool,
    /// Who holds `worker.lock`, if anyone (reset then exits with code 3).
    pub locked_by: Option<Holder>,
}

/// Plans a reset without changing anything (`reset --dry-run`, and the plan
/// shown before `Proceed? [y/N]`).
pub fn reset_plan(config: &Config) -> Result<ResetPlan> {
    let mut plan = ResetPlan::default();
    let exts = lower_exts(config);
    walk_generated(&config.cache_dir, &exts, &mut |p, mark| {
        if mark {
            plan.marks += 1
        } else {
            plan.variants += 1
        }
        let _ = p;
        Ok(())
    })?;
    let s = settings::settings_path(&config.state_dir);
    plan.has_settings = s.exists();
    for p in [s, imagenext_core::meta::records_dir(&config.state_dir)] {
        if p.exists() {
            plan.state.push(p);
        }
    }
    let lp = worker_lock_path(config);
    if let Some(h) = lock::read_holder(&lp) {
        if lock::stale_reason(&lp, &h, SystemTime::now()).is_none() {
            plan.locked_by = Some(h);
        }
    }
    Ok(plan)
}

/// Removes the variants (`*.<image ext>.webp|avif`) and marks (`.none`) under
/// `cache_dir`, and the settings and records under `state_dir`, under the
/// site's `worker.lock` ([`Error::Locked`], exit code 3, while a run or
/// imagenext-watch works). Other files are left alone. Refuses a state
/// directory that belongs to another cache ([`Error::StateMismatch`]); an
/// unknown layout is fine (reset is how a new layout is written). Returns the
/// number of variants and marks removed. Close any [`Worker`] of this site
/// first (its record database is removed).
pub fn reset(config: &Config, log: &Logger) -> Result<u64> {
    let lock = lock_site(config, log)?;
    reset_locked(config, &lock)
}

/// [`reset`] for a caller that holds the lock (imagenext-watch after
/// `config.stale`).
pub fn reset_locked(config: &Config, _lock: &WorkerLock) -> Result<u64> {
    match settings::check(config) {
        Ok(_) | Err(Error::CacheLayout { .. }) => {}
        Err(e) => return Err(e),
    }
    let mut removed = 0;
    let exts = lower_exts(config);
    walk_generated(&config.cache_dir, &exts, &mut |p, _| {
        perms::remove_file(p)?;
        removed += 1;
        Ok(())
    })?;
    perms::remove_file(&settings::settings_path(&config.state_dir))?;
    for dir in [
        imagenext_core::meta::records_dir(&config.state_dir),
        attempts::attempts_dir(&config.state_dir),
    ] {
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| Error::Io {
                path: dir.display().to_string(),
                source: e,
            })?;
        }
    }
    Ok(removed)
}

fn lower_exts(config: &Config) -> Vec<String> {
    config.extensions.iter().map(|e| e.to_ascii_lowercase()).collect()
}

/// Calls `f(path, is_mark)` for every variant and mark under `dir`.
fn walk_generated(dir: &Path, exts: &[String], f: &mut dyn FnMut(&Path, bool) -> Result<()>) -> Result<()> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    for e in entries.flatten() {
        let p = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            walk_generated(&p, exts, f)?;
            continue;
        }
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        if generated_original(&name, exts).is_some() {
            f(&p, name.ends_with(MARK_SUFFIX))?;
        }
    }
    Ok(())
}

/// For a file name in the cache, the original's name when the file is a
/// variant or a mark image/next wrote (`a.jpg.webp`, `a.jpg.avif.none`).
fn generated_original<'a>(name: &'a str, exts: &[String]) -> Option<&'a str> {
    let name_lc = name.to_ascii_lowercase();
    let unmarked = name_lc.strip_suffix(MARK_SUFFIX).unwrap_or(&name_lc);
    let stem_len = [".webp", ".avif"]
        .iter()
        .find_map(|v| unmarked.strip_suffix(v).map(str::len))?;
    let (_, ext) = unmarked[..stem_len].rsplit_once('.')?;
    exts.iter().any(|x| x == ext).then(|| &name[..stem_len])
}

/// Collects the originals that have variants or marks in the cache.
fn cache_files(config: &Config, dir: &Path, rel_dir: &str, out: &mut Vec<RelPath>) {
    let exts = lower_exts(config);
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let Some(name) = e.file_name().to_str().map(String::from) else {
            continue;
        };
        if name.starts_with('.') || is_temp_name(&name) {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        let joined = |n: &str| {
            if rel_dir.is_empty() {
                n.to_string()
            } else {
                format!("{rel_dir}/{n}")
            }
        };
        if ft.is_dir() {
            cache_files(config, &e.path(), &joined(&name), out);
        } else if let Some(orig) = generated_original(&name, &exts) {
            if let Ok(rel) = RelPath::parse(&joined(orig)) {
                if !out.contains(&rel) {
                    out.push(rel);
                }
            }
        }
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// The start of the reason given to originals outside `min_size` / `max_size`.
const SIZE_REASON: &str = "size ";

/// `Some(reason)` when an original of `size` bytes is outside `min_size` /
/// `max_size`: such originals are served as they are (a `.none` mark).
fn size_out_of_range(size: u64, config: &Config) -> Option<String> {
    if config.min_size.0 > 0 && size <= config.min_size.0 {
        return Some(format!(
            "{SIZE_REASON}{size} bytes is at or below min_size ({})",
            config.min_size
        ));
    }
    if config.max_size.0 > 0 && size > config.max_size.0 {
        return Some(format!(
            "{SIZE_REASON}{size} bytes is above max_size ({})",
            config.max_size
        ));
    }
    None
}

/// `Record::digest`: SHA-256 (lowercase hex) of the conversion settings and the original, so a variant is re-stamped
/// only when the same settings would convert the same bytes (another policy or quality converts again).
fn digest(config: &Config, bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(config.conversion_hash().as_bytes());
    h.update(b"\n");
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Sets a cache file's modification time to the original's.
fn set_modified(path: &Path, time: SystemTime) -> std::io::Result<()> {
    std::fs::File::options().write(true).open(path)?.set_modified(time)
}
