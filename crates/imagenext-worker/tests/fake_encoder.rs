//! The conversion pipeline with a fake encoder ([`Worker::with_encoder`]):
//! every outcome is driven by the test (sizes, errors, notes, changes during
//! the conversion) without decoding real images, so the thresholds and the
//! files written for each outcome are checked exactly.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use imagenext_codec as codec;
use imagenext_core::log::{LogFormat, LogLevel};
use imagenext_core::perms::Perms;
use imagenext_core::slots::{self, Acquired};
use imagenext_core::MetaRead as _;
use imagenext_core::{exit, Config, Form, Format, Logger, Outcome, Platform, RelPath};
use imagenext_worker::{Converted, Encoder, RunOptions, Worker};

type Answer = dyn Fn(Format, &[u8]) -> codec::Result<codec::Output> + Send + Sync;

/// Answers with `f`, counts calls and the largest number of calls at once.
#[derive(Clone)]
struct Fake {
    f: Arc<Answer>,
    calls: Arc<AtomicUsize>,
    running: Arc<AtomicUsize>,
    most: Arc<AtomicUsize>,
}

impl Fake {
    fn new(f: impl Fn(Format, &[u8]) -> codec::Result<codec::Output> + Send + Sync + 'static) -> Fake {
        Fake {
            f: Arc::new(f),
            calls: Arc::default(),
            running: Arc::default(),
            most: Arc::default(),
        }
    }

    /// WebP and AVIF of these sizes for every original.
    fn sizes(webp: usize, avif: usize) -> Fake {
        Fake::new(move |f, _| {
            Ok(out(match f {
                Format::Webp => webp,
                Format::Avif => avif,
            }))
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl Encoder for Fake {
    fn encode(&self, _: &Config, f: Format, data: &[u8]) -> codec::Result<codec::Output> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(now, Ordering::SeqCst);
        let r = (self.f)(f, data);
        self.running.fetch_sub(1, Ordering::SeqCst);
        r
    }
}

fn out(n: usize) -> codec::Output {
    codec::Output {
        data: vec![7u8; n],
        notes: Vec::new(),
    }
}

struct Site {
    _dir: tempfile::TempDir,
    root: PathBuf,
    config: Config,
}

impl Site {
    fn cache(&self, p: &str) -> PathBuf {
        self.config.cache_dir.join(p)
    }

    fn write(&self, p: &str, len: usize) {
        self.write_at(p, len, 1_700_000_000);
    }

    /// Writes an original with this modification time (no sleeping to change it).
    fn write_at(&self, p: &str, len: usize, secs: u64) {
        self.write_bytes_at(p, &vec![1u8; len], secs);
    }

    /// Replaces an original with other contents of the same size, at this time.
    fn replace_at(&self, p: &str, len: usize, secs: u64) {
        self.write_bytes_at(p, &vec![2u8; len], secs);
    }

    fn write_bytes_at(&self, p: &str, bytes: &[u8], secs: u64) {
        let path = self.root.join(p);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        let f = std::fs::File::options().write(true).open(&path).unwrap();
        f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }
}

/// A root with `img/a.jpg` (1000 bytes, not a real JPEG: the encoder is fake).
fn site(extra: &str) -> Site {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("html");
    // min_size = "0": the fake originals are a few hundred bytes (below the default 5KB).
    let min = if extra.contains("min_size") {
        ""
    } else {
        "min_size = \"0\"\n"
    };
    let text =
        format!("root = \"html\"\nstate_dir = \"state\"\nrecords_map_size_mb = 16\nmin_free = \"0\"\n{min}{extra}");
    std::fs::create_dir_all(&root).unwrap();
    let config = Config::parse(Form::Batch, &text, dir.path(), &Platform::current()).unwrap();
    let s = Site {
        _dir: dir,
        root,
        config,
    };
    s.write("img/a.jpg", 1000);
    s
}

fn rel(s: &str) -> RelPath {
    RelPath::parse(s).unwrap()
}

fn worker(s: &Site, fake: &Fake) -> Worker {
    Worker::open(s.config.clone()).unwrap().with_encoder(fake.clone())
}

fn record(c: Converted) -> imagenext_core::Record {
    match c {
        Converted::Done(r) => r,
        other => panic!("not converted: {other:?}"),
    }
}

fn mtime(p: &Path) -> std::time::SystemTime {
    std::fs::metadata(p).unwrap().modified().unwrap()
}

#[test]
fn min_saving_is_a_threshold_on_the_original_size() {
    // min_saving 0.1 of 1000 bytes: 900 is adopted (equal counts), 901 is not.
    let s = site("policy = \"smallest\"\nmin_saving = 0.1\n");
    let w = worker(&s, &Fake::sizes(900, 901));
    let r = record(w.convert(&rel("img/a.jpg")).unwrap());
    assert_eq!(r.webp, Some(Outcome::Adopted { size: 900 }));
    assert_eq!(r.avif, Some(Outcome::Rejected { size: 901 }));
    assert_eq!(std::fs::read(s.cache("img/a.jpg.webp")).unwrap().len(), 900);
    assert!(!s.cache("img/a.jpg.webp.none").exists());
    assert!(!s.cache("img/a.jpg.avif").exists());
    let mark = s.cache("img/a.jpg.avif.none");
    assert_eq!(std::fs::metadata(&mark).unwrap().len(), 0, "a mark is empty");
    // Both files carry the original's time.
    let orig = mtime(&s.root.join("img/a.jpg"));
    assert_eq!(mtime(&s.cache("img/a.jpg.webp")), orig);
    assert_eq!(mtime(&mark), orig);
}

#[test]
fn min_saving_zero_adopts_an_equal_size_and_rejects_a_larger_one() {
    let s = site("policy = \"smallest\"\nmin_saving = 0\n");
    let w = worker(&s, &Fake::sizes(1000, 1001));
    let r = record(w.convert(&rel("img/a.jpg")).unwrap());
    assert_eq!(r.webp, Some(Outcome::Adopted { size: 1000 }));
    assert_eq!(r.avif, Some(Outcome::Rejected { size: 1001 }));
}

#[test]
fn a_rejected_variant_replaces_an_adopted_one_with_a_mark() {
    let s = site("policy = \"webp\"\nmin_saving = 0.1\n");
    record(worker(&s, &Fake::sizes(100, 0)).convert(&rel("img/a.jpg")).unwrap());
    assert!(s.cache("img/a.jpg.webp").exists());
    // The original is replaced; the new variant does not save enough.
    s.replace_at("img/a.jpg", 1000, 1_700_000_100);
    let r = record(worker(&s, &Fake::sizes(999, 0)).convert(&rel("img/a.jpg")).unwrap());
    assert_eq!(r.webp, Some(Outcome::Rejected { size: 999 }));
    assert!(
        !s.cache("img/a.jpg.webp").exists(),
        "an old variant is never left behind"
    );
    assert!(s.cache("img/a.jpg.webp.none").exists());
}

#[test]
fn smallest_keeps_the_webp_and_an_avif_only_when_it_is_smaller() {
    // Tie: the WebP only.
    let s = site("policy = \"smallest\"\n");
    let r = record(worker(&s, &Fake::sizes(500, 500)).convert(&rel("img/a.jpg")).unwrap());
    assert_eq!(r.webp, Some(Outcome::Adopted { size: 500 }));
    assert_eq!(r.avif, Some(Outcome::Rejected { size: 500 }));
    assert!(s.cache("img/a.jpg.webp").exists());
    assert!(s.cache("img/a.jpg.avif.none").exists() && !s.cache("img/a.jpg.avif").exists());

    // AVIF smaller: both.
    let s = site("policy = \"smallest\"\n");
    let r = record(worker(&s, &Fake::sizes(500, 499)).convert(&rel("img/a.jpg")).unwrap());
    assert_eq!(r.avif, Some(Outcome::Adopted { size: 499 }));
    assert!(s.cache("img/a.jpg.webp").exists() && s.cache("img/a.jpg.avif").exists());

    // WebP rejected, AVIF adopted: the AVIF stays (nothing to compare with).
    let s = site("policy = \"smallest\"\nmin_saving = 0.1\n");
    let r = record(worker(&s, &Fake::sizes(950, 600)).convert(&rel("img/a.jpg")).unwrap());
    assert_eq!(r.webp, Some(Outcome::Rejected { size: 950 }));
    assert_eq!(r.avif, Some(Outcome::Adopted { size: 600 }));
    assert!(s.cache("img/a.jpg.avif").exists() && s.cache("img/a.jpg.webp.none").exists());
}

#[test]
fn unsupported_and_failed_leave_marks_and_are_logged() {
    let s = site("policy = \"smallest\"\n");
    let fake = Fake::new(|f, _| match f {
        Format::Webp => Err(codec::Error::Unsupported("CMYK without a profile".into())),
        Format::Avif => Err(codec::Error::Encode("boom".into())),
    });
    let (log, lines) = Logger::memory("batch", LogLevel::Info, LogFormat::Text);
    let w = Worker::open_with_log(s.config.clone(), log).unwrap().with_encoder(fake);
    let r = record(w.convert(&rel("img/a.jpg")).unwrap());
    assert_eq!(
        r.webp,
        Some(Outcome::Unsupported {
            reason: "CMYK without a profile".into()
        })
    );
    assert!(matches!(&r.avif, Some(Outcome::Failed { reason }) if reason.contains("boom")));
    assert!(s.cache("img/a.jpg.webp.none").exists() && s.cache("img/a.jpg.avif.none").exists());
    let l = lines.lock().unwrap().join("\n");
    assert!(l.contains("webp=unsupported"), "{l}");
    assert!(l.contains("convert.failed") && l.contains("avif=failed"), "{l}");
    drop(l);
    // Fresh afterwards: the marks count as converted; nothing is retried.
    assert_eq!(w.convert(&rel("img/a.jpg")).unwrap(), Converted::Fresh);
}

#[test]
fn summary_counts_outcomes_and_the_smallest_adopted_size() {
    let s = site("policy = \"smallest\"\nmin_saving = 0.1\n");
    s.write("img/b.png", 2000);
    s.write("img/c.gif", 10);
    s.write("img/page.html", 10);
    // a.jpg (1000): webp 400 adopted, avif 300 adopted -> after 300
    // b.png (2000): webp 400, avif 300 adopted -> 300
    // c.gif (10): both fail -> after 10
    let fake = Fake::new(|f, data| {
        if data.len() == 10 {
            return Err(codec::Error::Decode("truncated".into()));
        }
        Ok(out(if f == Format::Webp { 400 } else { 300 }))
    });
    let sum = worker(&s, &fake).batch(RunOptions::default()).unwrap();
    assert_eq!(sum.converted, 3, "{sum:?}");
    assert_eq!((sum.adopted, sum.rejected, sum.failed, sum.unsupported), (4, 0, 2, 0));
    assert_eq!(sum.bytes_before, 3010);
    assert_eq!(sum.bytes_after, 610);
    assert_eq!(sum.exit_code(), exit::OK, "images that fail are not errors");
    assert_eq!(fake.calls(), 6, "the page is not an image");
    // Second run: everything fresh, no encoder calls.
    let sum = worker(&s, &fake).batch(RunOptions::default()).unwrap();
    assert_eq!((sum.converted, sum.fresh), (0, 3));
    assert_eq!(fake.calls(), 6);
}

#[test]
fn notes_are_recorded_once() {
    let s = site("policy = \"smallest\"\n");
    let fake = Fake::new(|_, _| {
        Ok(codec::Output {
            data: vec![0; 10],
            notes: vec![codec::Note::ExifDropped, codec::Note::IccKept],
        })
    });
    let r = record(worker(&s, &fake).convert(&rel("img/a.jpg")).unwrap());
    assert_eq!(r.notes, vec!["ExifDropped".to_string(), "IccKept".to_string()]);
}

#[test]
fn an_original_changed_during_the_conversion_publishes_nothing() {
    let s = site("policy = \"webp\"\n");
    let path = s.root.join("img/a.jpg");
    let fake = Fake::new(move |_, _| {
        // Another deploy writes the original while it is encoded.
        std::fs::write(&path, vec![2u8; 1200]).unwrap();
        Ok(out(10))
    });
    let (log, lines) = Logger::memory("batch", LogLevel::Info, LogFormat::Text);
    let w = Worker::open_with_log(s.config.clone(), log)
        .unwrap()
        .with_encoder(fake.clone());
    assert_eq!(
        w.convert(&rel("img/a.jpg")).unwrap(),
        Converted::ChangedDuringConversion
    );
    assert!(!s.cache("img/a.jpg.webp").exists() && !s.cache("img/a.jpg.webp.none").exists());
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("convert.changed")));
    // The next attempt converts the new original.
    let w = worker(&s, &Fake::sizes(10, 10));
    let r = record(w.convert(&rel("img/a.jpg")).unwrap());
    assert_eq!(r.source.size, 1200);
}

#[test]
fn originals_outside_min_size_and_max_size_are_left_as_they_are() {
    // a.jpg is 1200 bytes: above max_size = 1KB, and at or below min_size = 2KB.
    for (settings, word) in [
        ("max_size = \"1KB\"\n", "max_size"),
        ("min_size = \"2KB\"\n", "min_size"),
    ] {
        let s = site(&format!("policy = \"webp\"\n{settings}"));
        s.write("img/a.jpg", 1200);
        let fake = Fake::sizes(10, 10);
        let r = record(worker(&s, &fake).convert(&rel("img/a.jpg")).unwrap());
        assert!(
            matches!(&r.webp, Some(Outcome::Unsupported { reason }) if reason.contains(word)),
            "{settings}: {:?}",
            r.webp
        );
        assert_eq!(fake.calls(), 0, "{settings}: not read, not encoded");
        assert!(
            s.cache("img/a.jpg.webp.none").exists(),
            "{settings}: a mark, so it is not tried again"
        );
    }
}

#[test]
fn a_policy_change_removes_the_formats_no_longer_wanted() {
    let s = site("policy = \"smallest\"\n");
    record(worker(&s, &Fake::sizes(10, 9)).convert(&rel("img/a.jpg")).unwrap());
    assert!(s.cache("img/a.jpg.avif").exists());
    // Another policy (stale settings aside) once the original is replaced.
    s.write_at("img/a.jpg", 1000, 1_700_000_100);
    let mut c = s.config.clone();
    c.policy = imagenext_core::config::Policy::Webp;
    let w = Worker::open(c).unwrap().with_encoder(Fake::sizes(10, 10));
    record(w.convert(&rel("img/a.jpg")).unwrap());
    assert!(s.cache("img/a.jpg.webp").exists());
    assert!(!s.cache("img/a.jpg.avif").exists() && !s.cache("img/a.jpg.avif.none").exists());
}

#[test]
fn a_missing_original_removes_its_variants_and_marks() {
    let s = site("policy = \"smallest\"\nmin_saving = 0.1\n");
    record(worker(&s, &Fake::sizes(10, 999)).convert(&rel("img/a.jpg")).unwrap());
    assert!(s.cache("img/a.jpg.webp").exists() && s.cache("img/a.jpg.avif.none").exists());
    std::fs::remove_file(s.root.join("img/a.jpg")).unwrap();
    let w = worker(&s, &Fake::sizes(10, 10));
    assert_eq!(w.convert(&rel("img/a.jpg")).unwrap(), Converted::Missing);
    assert!(!s.cache("img/a.jpg.webp").exists() && !s.cache("img/a.jpg.avif.none").exists());
    // Out of scope: never converted, nothing touched.
    assert_eq!(w.convert(&rel("img/page.html")).unwrap(), Converted::OutOfScope);
    assert_eq!(w.convert_now(&rel("img/page.html")).unwrap(), Converted::OutOfScope);
}

#[test]
fn convert_now_does_not_convert_what_another_process_converts() {
    let s = site("policy = \"webp\"\njobs = 2\n");
    let fake = Fake::sizes(10, 10);
    let w = worker(&s, &fake);
    let held = slots::acquire(
        &s.config.state_dir,
        2,
        &rel("img/a.jpg"),
        &Perms::inherit(),
        std::time::SystemTime::now(),
    )
    .unwrap();
    assert!(matches!(held, Acquired::Slot(_)));
    assert_eq!(w.convert_now(&rel("img/a.jpg")).unwrap(), Converted::AlreadyConverting);
    assert_eq!(fake.calls(), 0);
    // Another image takes the second slot.
    s.write("img/b.jpg", 1000);
    assert!(matches!(w.convert_now(&rel("img/b.jpg")).unwrap(), Converted::Done(_)));
    drop(held);
    assert!(matches!(w.convert_now(&rel("img/a.jpg")).unwrap(), Converted::Done(_)));
}

#[test]
fn a_zero_time_limit_converts_nothing() {
    let s = site("policy = \"webp\"\n");
    let fake = Fake::sizes(10, 10);
    let sum = worker(&s, &fake)
        .batch(RunOptions {
            max_duration: Some(Duration::ZERO),
            trigger: "run",
        })
        .unwrap();
    assert!(sum.incomplete && sum.converted == 0, "{sum:?}");
    assert_eq!(sum.exit_code(), exit::INCOMPLETE);
    assert_eq!(sum.pruned, 0, "an incomplete run does not prune");
    assert_eq!(fake.calls(), 0);
    // The next run without a limit does everything.
    let sum = worker(&s, &fake).batch(RunOptions::default()).unwrap();
    assert!(!sum.incomplete && sum.converted == 1, "{sum:?}");
}

#[test]
fn jobs_convert_in_parallel_up_to_the_setting() {
    let s = site("policy = \"webp\"\njobs = 3\n");
    for n in 0..12 {
        s.write(&format!("img/{n}.jpg"), 1000);
    }
    // The first three conversions wait for each other: they only all finish
    // if three run at once.
    let barrier = Arc::new(std::sync::Barrier::new(3));
    let first = Arc::new(AtomicUsize::new(0));
    let fake = Fake::new(move |_, _| {
        if first.fetch_add(1, Ordering::SeqCst) < 3 {
            barrier.wait();
        }
        Ok(out(10))
    });
    let sum = worker(&s, &fake).batch(RunOptions::default()).unwrap();
    assert_eq!(sum.converted, 13);
    assert_eq!(fake.most.load(Ordering::SeqCst), 3, "never more than jobs at once");
}

#[test]
fn disk_low_during_a_run_stops_it_without_marking_it_incomplete() {
    let s = site("policy = \"webp\"\njobs = 1\n");
    for n in 0..4 {
        s.write(&format!("img/{n}.jpg"), 1000);
    }
    let mut w = Worker::open(s.config.clone()).unwrap();
    w.set_disk_guard(imagenext_core::disk::DiskGuard::fake(
        imagenext_core::Size(1000),
        1 << 20,
    ));
    // Free space drops after the second conversion.
    let calls = Arc::new(AtomicUsize::new(0));
    let w = {
        let calls = calls.clone();
        w.with_encoder(Fake::new(move |_, _| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(out(10))
        }))
    };
    let sum = std::thread::scope(|sc| {
        let h = sc.spawn(|| {
            // Lower the free space once two images were encoded.
            while calls.load(Ordering::SeqCst) < 2 {
                std::thread::yield_now();
            }
            w.disk().set_free(10);
        });
        let sum = w.batch(RunOptions::default()).unwrap();
        h.join().unwrap();
        sum
    });
    assert!(sum.disk_low, "{sum:?}");
    assert!(!sum.incomplete, "disk_low is not --max-time");
    assert!(sum.converted < 5, "{sum:?}");
    assert_eq!(sum.pruned, 0);
}

#[cfg(unix)]
#[test]
fn a_write_that_fails_returns_the_error_and_leaves_no_temporary_files() {
    use std::os::unix::fs::PermissionsExt;
    if imagenext_core::perms::is_root() {
        return; // root writes anyway
    }
    let s = site("policy = \"webp\"\n");
    let (log, lines) = Logger::memory("batch", LogLevel::Info, LogFormat::Text);
    let w = Worker::open_with_log(s.config.clone(), log)
        .unwrap()
        .with_encoder(Fake::sizes(10, 10));
    let dir = s.cache("img");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let r = w.convert(&rel("img/a.jpg"));
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(r.is_err(), "{r:?}");
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("fs.error")));
    let left: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert!(left.is_empty(), "{left:?}");
    // In a batch the error is collected, the run goes on, exit code stays 0.
    s.write("other/b.jpg", 1000);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let sum = w.batch(RunOptions::default());
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let sum = sum.unwrap();
    assert_eq!(sum.errors.len(), 1, "{sum:?}");
    assert!(sum.errors[0].starts_with("img/a.jpg: "), "{sum:?}");
    assert_eq!(sum.converted, 1, "other/b.jpg: {sum:?}");
}

#[cfg(unix)]
#[test]
fn variants_get_file_mode_and_group_whatever_the_umask() {
    use std::os::unix::fs::MetadataExt;
    let s = site("policy = \"webp\"\nfile_mode = \"0604\"\ndir_mode = \"0711\"\n");
    // A restrictive umask must not change what is written.
    let old = unsafe { libc_umask(0o077) };
    let r = worker(&s, &Fake::sizes(10, 10)).convert(&rel("img/a.jpg"));
    unsafe { libc_umask(old) };
    record(r.unwrap());
    let mode = |p: &Path| std::fs::metadata(p).unwrap().mode() & 0o7777;
    assert_eq!(mode(&s.cache("img/a.jpg.webp")), 0o604);
    assert_eq!(mode(&s.cache("img")), 0o711);
}

#[cfg(any(target_os = "macos", target_os = "freebsd"))]
type ModeT = u16;
#[cfg(all(unix, not(any(target_os = "macos", target_os = "freebsd"))))]
type ModeT = u32;

#[cfg(unix)]
extern "C" {
    #[link_name = "umask"]
    fn libc_umask(mask: ModeT) -> ModeT;
}

/// A deploy rewrites every original (a checkout gives each file the time of the checkout, `rsync -a` copies it, and the
/// file is replaced: another inode). Unchanged contents keep their variants: re-stamped, not converted again.
#[test]
fn a_deploy_that_rewrites_unchanged_originals_restamps_instead_of_converting() {
    let s = site("policy = \"smallest\"\n");
    let fake = Fake::sizes(400, 300);
    let w = worker(&s, &fake);
    let a = rel("img/a.jpg");
    assert!(matches!(w.convert(&a).unwrap(), Converted::Done(_)));
    assert_eq!(fake.calls(), 2);
    let digest = w.meta().unwrap().get(&a).unwrap().unwrap().digest;
    assert_eq!(
        digest.as_deref().map(str::len),
        Some(64),
        "the record keeps the SHA-256 of the original"
    );

    // Same bytes, new file, new time (and inode).
    let path = s.root.join("img/a.jpg");
    std::fs::remove_file(&path).unwrap();
    s.write_at("img/a.jpg", 1000, 1_800_000_000);
    assert!(matches!(w.convert(&a).unwrap(), Converted::Fresh));
    assert_eq!(fake.calls(), 2, "nothing was encoded again");
    let now = imagenext_core::FileStat::of(&path).unwrap();
    for p in ["img/a.jpg.webp", "img/a.jpg.avif"] {
        let v = imagenext_core::FileStat::of(&s.cache(p)).unwrap();
        assert!(
            v.same_time(&now),
            "{p} carries the new time of the original, so every form serves it"
        );
    }
    let r = w.meta().unwrap().get(&a).unwrap().unwrap();
    assert!(now.matches(&r.source, true), "the record follows the new file");
    assert!(matches!(w.convert(&a).unwrap(), Converted::Fresh));
    assert_eq!(fake.calls(), 2);

    // Same size, other bytes: converted again.
    let p = s.root.join("img/a.jpg");
    std::fs::write(&p, vec![2u8; 1000]).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_900_000_000))
        .unwrap();
    assert!(matches!(w.convert(&a).unwrap(), Converted::Done(_)));
    assert_eq!(fake.calls(), 4);
}

/// Without a digest (records written before it, or records off) a rewritten original is converted again, as before.
#[test]
fn no_digest_or_no_records_converts_again() {
    let s = site("records = \"off\"\n");
    let fake = Fake::sizes(400, 300);
    let w = worker(&s, &fake);
    let a = rel("img/a.jpg");
    w.convert(&a).unwrap();
    s.write_at("img/a.jpg", 1000, 1_800_000_000);
    assert!(matches!(w.convert(&a).unwrap(), Converted::Done(_)));
    assert_eq!(fake.calls(), 2);

    let s = site("");
    let w = worker(&s, &fake);
    w.convert(&a).unwrap();
    let meta = w.meta().unwrap();
    let mut r = meta.get(&a).unwrap().unwrap();
    r.digest = None;
    meta.put(&a, &r).unwrap();
    s.write_at("img/a.jpg", 1000, 1_800_000_000);
    assert!(
        matches!(w.convert(&a).unwrap(), Converted::Done(_)),
        "an older record converts once, then has a digest"
    );
    assert!(meta.get(&a).unwrap().unwrap().digest.is_some());
}

/// A rewritten original whose variant was deleted is converted again (the variant is not re-created from the record).
#[test]
fn a_missing_variant_is_not_restamped() {
    let s = site("");
    let fake = Fake::sizes(400, 300);
    let w = worker(&s, &fake);
    let a = rel("img/a.jpg");
    w.convert(&a).unwrap();
    std::fs::remove_file(s.cache("img/a.jpg.webp")).unwrap();
    s.write_at("img/a.jpg", 1000, 1_800_000_000);
    assert!(matches!(w.convert(&a).unwrap(), Converted::Done(_)));
    assert!(s.cache("img/a.jpg.webp").is_file());
}

/// The request-driven forms start one converter per image after the response, and a page's images arrive together:
/// with `jobs = 1` most of them find the slot busy. A deploy that only rewrote the originals must not wait for a slot
/// (issue #4): `convert_now` re-stamps first, and `restamp_sweep` re-stamps the whole site at once.
#[test]
fn a_rewritten_original_is_restamped_without_a_slot_and_the_site_with_it() {
    let s = site("");
    let fake = Fake::sizes(400, 300);
    let w = worker(&s, &fake);
    for p in ["img/a.jpg", "img/b.jpg", "img/c.jpg"] {
        s.write(p, 1000);
        w.convert(&rel(p)).unwrap();
    }
    s.write("img/new.jpg", 1000);
    assert_eq!(fake.calls(), 3);
    assert_eq!(w.restamped(), 0);
    // The deploy: same bytes, another time. c.jpg really changed.
    for p in ["img/a.jpg", "img/b.jpg"] {
        s.write_at(p, 1000, 1_800_000_000);
    }
    s.replace_at("img/c.jpg", 1000, 1_800_000_000);

    let perms = Perms::state(&s.config).unwrap();
    let held = slots::acquire(
        &s.config.state_dir,
        1,
        &rel("img/other.jpg"),
        &perms,
        std::time::SystemTime::now(),
    )
    .unwrap();
    assert!(matches!(held, Acquired::Slot(_)));
    assert!(
        matches!(w.convert_now(&rel("img/a.jpg")).unwrap(), Converted::Fresh),
        "re-stamped although the slot is busy"
    );
    assert_eq!(w.restamped(), 1);
    assert!(
        matches!(w.convert_now(&rel("img/c.jpg")).unwrap(), Converted::Busy),
        "a real conversion still waits for a slot"
    );

    // Another converter re-stamps the site: this one leaves it.
    let lock_path = slots::restamp_lock_path(&s.config.state_dir);
    let other = imagenext_core::lock::try_lock(&lock_path, None, &perms, std::time::SystemTime::now()).unwrap();
    assert_eq!(w.restamp_sweep().unwrap(), None);
    drop(other);
    assert!(!lock_path.exists());

    assert_eq!(
        w.restamp_sweep().unwrap(),
        Some(1),
        "b.jpg; c.jpg changed, new.jpg never converted"
    );
    assert!(!lock_path.exists(), "the lock is released");
    assert_eq!(fake.calls(), 3, "nothing encoded");
    let b = imagenext_core::FileStat::of(&s.root.join("img/b.jpg")).unwrap();
    assert!(imagenext_core::FileStat::of(&s.cache("img/b.jpg.webp"))
        .unwrap()
        .same_time(&b));
    assert!(matches!(w.convert_now(&rel("img/b.jpg")).unwrap(), Converted::Fresh));
    drop(held);
    assert!(matches!(w.convert_now(&rel("img/c.jpg")).unwrap(), Converted::Done(_)));
}

/// The requested original cannot be re-stamped (its record lacks the digest: the records could not be opened when it
/// was converted) but the rest of the site can: `met_rewritten` still asks for the sweep (#4, seen on CI).
#[test]
fn a_rewritten_original_without_a_digest_still_leads_to_the_sweep() {
    let s = site("");
    let fake = Fake::sizes(400, 300);
    let w = worker(&s, &fake);
    for p in ["img/a.jpg", "img/b.jpg"] {
        s.write(p, 1000);
        w.convert(&rel(p)).unwrap();
    }
    let meta = w.meta().unwrap();
    let mut r = meta.get(&rel("img/a.jpg")).unwrap().unwrap();
    r.digest = None;
    meta.put(&rel("img/a.jpg"), &r).unwrap();
    assert!(!w.met_rewritten());
    for p in ["img/a.jpg", "img/b.jpg"] {
        s.write_at(p, 1000, 1_800_000_000);
    }
    assert!(matches!(w.convert_now(&rel("img/a.jpg")).unwrap(), Converted::Done(_)));
    assert_eq!(w.restamped(), 0);
    assert!(w.met_rewritten(), "a.jpg had variants with another time");
    assert_eq!(w.restamp_sweep().unwrap(), Some(1), "b.jpg");
    assert_eq!(fake.calls(), 3, "only a.jpg was converted again");
}

/// A process that dies in the encoder (a crash, the out-of-memory killer) leaves the count written before: after
/// three deaths the image gets a mark, so nothing tries it again. The deaths are real processes (this test's binary).
#[test]
fn an_image_that_kills_the_process_is_given_up() {
    const VAR: &str = "INX_TEST_DIE_IN";
    let open = |dir: &Path, f: Fake| {
        let text =
            "root = \"html\"\nstate_dir = \"state\"\nrecords_map_size_mb = 16\nmin_free = \"0\"\nmin_size = \"0\"\n";
        let config = Config::parse(Form::Batch, text, dir, &Platform::current()).unwrap();
        Worker::open(config).unwrap().with_encoder(f)
    };
    if let Some(dir) = std::env::var_os(VAR) {
        let _ = open(Path::new(&dir), Fake::new(|_, _| std::process::exit(99))).convert(&rel("img/a.jpg"));
        unreachable!("the encoder ends the process");
    }
    let s = site("");
    let dir = s._dir.path();
    let die = || {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "an_image_that_kills_the_process_is_given_up"])
            .env(VAR, dir)
            .output()
            .unwrap()
            .status
            .code()
    };
    for _ in 0..3 {
        assert_eq!(die(), Some(99));
        assert!(!s.cache("img/a.jpg.webp.none").exists());
    }
    let fake = Fake::sizes(10, 10);
    let r = record(open(dir, fake.clone()).convert(&rel("img/a.jpg")).unwrap());
    assert!(
        matches!(&r.webp, Some(Outcome::Failed { reason }) if reason.contains("3 times")),
        "{r:?}"
    );
    assert_eq!(fake.calls(), 0);
    assert!(s.cache("img/a.jpg.webp.none").exists());
    assert_eq!(std::fs::read_dir(dir.join("state/attempts")).unwrap().count(), 0);
    // A replaced image is tried as usual.
    s.replace_at("img/a.jpg", 1000, 1_700_000_100);
    record(open(dir, fake.clone()).convert(&rel("img/a.jpg")).unwrap());
    assert_eq!(fake.calls(), 1);
}
