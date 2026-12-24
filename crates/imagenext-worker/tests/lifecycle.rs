//! On a real directory tree: batch, serve decisions, changes to the originals,
//! conversion after a response, files without records, time limits and reset.

use std::path::{Path, PathBuf};
use std::time::Duration;

use imagenext_core::perms::Perms;
use imagenext_core::{
    Action, Config, Decider, FileStat, Form, Format, Fs, Logger, MetaRead, MetaStore, Outcome, Platform, RelPath,
};
use imagenext_worker::{lock_site, reset, Converted, RunOptions, Worker};

const CHROME: &str = "image/avif,image/webp,image/apng,*/*;q=0.8";
const WEBP_ONLY: &str = "image/webp,*/*";
const LEGACY: &str = "image/png,image/*;q=0.8,*/*;q=0.5";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../imagenext-codec/testdata")
}

struct Site {
    _dir: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
    config: Config,
}

/// A document root with a few real images; the cache lives inside it.
fn site(policy: &str) -> Site {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("html");
    std::fs::create_dir_all(root.join("img/sub")).unwrap();
    for (src, dst) in [
        ("photo-like.jpg", "img/photo.jpg"),
        ("photo-like.png", "img/photo.png"),
        ("animated-3frames.gif", "img/anim.gif"),
        ("flat-color.png", "img/sub/flat.png"),
        ("exif6-real.jpg", "img/sub/rotated.JPG"),
    ] {
        std::fs::copy(fixtures().join(src), root.join(dst)).unwrap();
    }
    std::fs::write(root.join("index.html"), "<html></html>").unwrap();
    site_with(dir, root, &format!("policy = \"{policy}\"\n"))
}

/// The site's settings: `extra` is added to a batch.toml next to `html/`.
fn site_with(dir: tempfile::TempDir, root: PathBuf, extra: &str) -> Site {
    let text = format!(
        "root = \"html\"\nstate_dir = \"state\"\nrecords_map_size_mb = 16\nmin_free = \"0\"\nmin_size = \"0\"\n{extra}[avif]\npreset = \"fast\"\n"
    );
    let config = Config::parse(Form::Batch, &text, dir.path(), &Platform::current()).unwrap();
    Site {
        state: dir.path().join("state"),
        _dir: dir,
        root,
        config,
    }
}

fn rel(s: &str) -> RelPath {
    RelPath::parse(s).unwrap()
}

#[test]
fn batch_then_serve() {
    let s = site("webp");
    let w = Worker::open(s.config.clone()).unwrap();
    let sum = w.batch(RunOptions::default()).unwrap();
    assert_eq!(sum.converted, 5, "{sum:?}");
    assert!(sum.errors.is_empty(), "{:?}", sum.errors);
    assert!(sum.bytes_after < sum.bytes_before);

    let d = Decider::new(&s.config, w.meta(), &Fs);
    let cache = &s.config.cache_dir;
    match d.decide_url("/img/photo.jpg", Some(CHROME)) {
        Action::Variant { path, format, .. } => {
            assert_eq!(format, Format::Webp);
            assert_eq!(path, cache.join("img/photo.jpg.webp"));
            assert!(path.exists());
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        d.decide_url("/img/photo.jpg", Some(LEGACY)),
        Action::Original {
            convert: false,
            vary: true
        }
    );
    assert!(
        matches!(d.decide_url("/img/anim.gif", Some(WEBP_ONLY)), Action::Variant { .. }),
        "GIF -> WebP"
    );
    assert_eq!(d.decide_url("/index.html", Some(CHROME)), Action::Pass);
    assert_eq!(
        d.decide_url("/imagenext/img/photo.jpg.webp", Some(CHROME)),
        Action::Pass
    );

    // The EXIF-rotated JPEG (upper-case extension) went through, and the note was kept.
    let r = w.meta().unwrap().get(&rel("img/sub/rotated.JPG")).unwrap().unwrap();
    assert!(
        r.notes.iter().any(|n| n.contains("OrientationApplied(6)")),
        "{:?}",
        r.notes
    );

    // A tiny flat PNG does not shrink enough: rejected, no file, no Vary.
    let flat = w.meta().unwrap().get(&rel("img/sub/flat.png")).unwrap().unwrap();
    if let Some(Outcome::Rejected { .. }) = flat.webp {
        assert!(!cache.join("img/sub/flat.png.webp").exists());
        assert_eq!(
            d.decide_url("/img/sub/flat.png", Some(CHROME)),
            Action::Original {
                convert: false,
                vary: false
            }
        );
    }

    // A second run has nothing to do, and the cache was not scanned as sources.
    let again = w.batch(RunOptions::default()).unwrap();
    assert_eq!((again.converted, again.fresh), (0, 5), "{again:?}");
}

/// PNG -> WebP is lossless unless `lossless_png = false`; JPEG stays lossy (#13).
#[test]
fn png_is_lossless_by_default() {
    fn chunk(path: &Path) -> [u8; 4] {
        let b = std::fs::read(path).unwrap();
        b[12..16].try_into().unwrap()
    }
    let s = site("webp");
    assert!(s.config.webp.lossless_png);
    Worker::open(s.config.clone())
        .unwrap()
        .batch(RunOptions::default())
        .unwrap();
    let cache = &s.config.cache_dir;
    assert_eq!(&chunk(&cache.join("img/photo.png.webp")), b"VP8L", "lossless bitstream");
    assert_eq!(&chunk(&cache.join("img/photo.jpg.webp")), b"VP8 ", "JPEG stays lossy");

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("html");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::copy(fixtures().join("photo-like.png"), root.join("photo.png")).unwrap();
    let lossy = site_with(dir, root, "[webp]\nlossless_png = false\n");
    assert_ne!(lossy.config.conversion_hash(), s.config.conversion_hash());
    Worker::open(lossy.config.clone())
        .unwrap()
        .batch(RunOptions::default())
        .unwrap();
    assert_eq!(
        &chunk(&lossy.config.cache_dir.join("photo.png.webp")),
        b"VP8 ",
        "lossy on request"
    );
}

#[test]
fn changed_and_deleted_originals() {
    let s = site("webp");
    let w = Worker::open(s.config.clone()).unwrap();
    w.batch(RunOptions::default()).unwrap();
    let d = Decider::new(&s.config, w.meta(), &Fs);

    // Replace photo.jpg with another image: the old variant must not be served.
    std::fs::copy(fixtures().join("landscape-like.jpg"), s.root.join("img/photo.jpg")).unwrap();
    assert_eq!(
        d.decide_url("/img/photo.jpg", Some(CHROME)),
        Action::Original {
            convert: true,
            vary: true
        }
    );
    let sum = w.batch(RunOptions::default()).unwrap();
    assert_eq!(sum.converted, 1, "{sum:?}");
    assert!(matches!(
        d.decide_url("/img/photo.jpg", Some(CHROME)),
        Action::Variant { .. }
    ));

    // Delete photo.png: the batch prunes its record and variant.
    std::fs::remove_file(s.root.join("img/photo.png")).unwrap();
    assert_eq!(d.decide_url("/img/photo.png", Some(CHROME)), Action::NotFound);
    let sum = w.batch(RunOptions::default()).unwrap();
    assert_eq!(sum.pruned, 1, "{sum:?}");
    assert!(w.meta().unwrap().get(&rel("img/photo.png")).unwrap().is_none());
    assert!(!s.config.cache_dir.join("img/photo.png.webp").exists());

    // A variant deleted by hand: the record still says "variant", opening it
    // fails, so the original is sent and the image converted again.
    std::fs::remove_file(s.config.cache_dir.join("img/photo.jpg.webp")).unwrap();
    assert_eq!(
        d.verified(d.decide_url("/img/photo.jpg", Some(CHROME))),
        Action::Original {
            convert: true,
            vary: true
        }
    );
}

#[test]
fn convert_after_the_response() {
    let s = site("webp");
    let w = Worker::open(s.config.clone()).unwrap();
    let d = Decider::new(&s.config, w.meta(), &Fs);
    // What an adapter does on a miss: send the original, then convert that image.
    let photo = rel("img/photo.jpg");
    assert!(matches!(
        d.decide(&photo, Some(CHROME)),
        Action::Original { convert: true, .. }
    ));
    assert!(matches!(w.convert_now(&photo).unwrap(), Converted::Done(_)));
    assert!(matches!(d.decide(&photo, Some(CHROME)), Action::Variant { .. }));
    assert_eq!(w.convert_now(&photo).unwrap(), Converted::Fresh);

    // All slots busy (worker.jobs = 1): nothing is converted, nothing waits.
    let held = imagenext_core::slots::acquire(
        &s.config.state_dir,
        1,
        &rel("img/other.jpg"),
        &Perms::inherit(),
        std::time::SystemTime::now(),
    )
    .unwrap();
    assert!(matches!(held, imagenext_core::slots::Acquired::Slot(_)));
    assert_eq!(w.convert_now(&rel("img/anim.gif")).unwrap(), Converted::Busy);
    drop(held);
    assert!(matches!(
        w.convert_now(&rel("img/anim.gif")).unwrap(),
        Converted::Done(_)
    ));
}

#[test]
fn files_carry_the_originals_time_and_marks() {
    let s = site("webp");
    // Lossy, where the flat PNG does not shrink enough (losslessly it does): the mark is what is tested.
    let mut c = s.config.clone();
    c.webp.lossless_png = false;
    let w = Worker::open(c).unwrap();
    w.batch(RunOptions::default()).unwrap();
    let cache = &s.config.cache_dir;
    let original = FileStat::of(&s.root.join("img/photo.jpg")).unwrap();
    let variant = FileStat::of(&cache.join("img/photo.jpg.webp")).unwrap();
    assert!(variant.same_time(&original), "{variant:?} vs {original:?}");
    // The flat PNG does not shrink enough: an empty mark with the same time.
    if let Some(Outcome::Rejected { .. }) = w.meta().unwrap().get(&rel("img/sub/flat.png")).unwrap().unwrap().webp {
        let mark = FileStat::of(&cache.join("img/sub/flat.png.webp.none")).unwrap();
        assert_eq!(mark.size, 0);
        assert!(mark.same_time(&FileStat::of(&s.root.join("img/sub/flat.png")).unwrap()));
    } else {
        panic!("flat.png was expected to be rejected");
    }
    assert!(s.state.join("settings").exists());
    assert!(
        !cache.join(".imagenext").exists(),
        "nothing but variants and marks in the cache"
    );
}

#[test]
fn replaced_by_an_older_file() {
    let s = site("webp");
    let w = Worker::open(s.config.clone()).unwrap();
    w.batch(RunOptions::default()).unwrap();
    let d = Decider::new(&s.config, w.meta(), &Fs);
    let photo = s.root.join("img/photo.jpg");
    std::fs::copy(fixtures().join("landscape-like.jpg"), &photo).unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 86_400);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&photo)
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert_eq!(
        d.decide_url("/img/photo.jpg", Some(CHROME)),
        Action::Original {
            convert: true,
            vary: true
        },
        "an older original is still a change"
    );
    let off = Config {
        records: imagenext_core::Records::Off,
        ..s.config.clone()
    };
    let files_only = Decider::<MetaStore, _>::new(&off, None, &Fs);
    assert_eq!(
        files_only.decide_url("/img/photo.jpg", Some(CHROME)),
        Action::Original {
            convert: true,
            vary: true
        },
        "the files alone see it too"
    );
}

#[test]
fn records_off_and_broken_records_serve_the_same() {
    let s = site("webp");
    let mut off = s.config.clone();
    off.records = imagenext_core::Records::Off;
    let w = Worker::open(off.clone()).unwrap();
    assert!(w.meta().is_none());
    let sum = w.batch(RunOptions::default()).unwrap();
    assert_eq!(sum.converted, 5, "{sum:?}");
    assert!(!s.state.join("records").exists(), "no records written");
    let again = w.batch(RunOptions::default()).unwrap();
    assert_eq!((again.converted, again.fresh), (0, 5), "fresh from the files alone");

    let urls = [
        "/img/photo.jpg",
        "/img/photo.png",
        "/img/anim.gif",
        "/img/sub/flat.png",
        "/img/sub/rotated.JPG",
    ];
    let files_only = Decider::<MetaStore, _>::new(&off, None, &Fs);
    let answers: Vec<Action> = urls
        .iter()
        .map(|u| files_only.verified(files_only.decide_url(u, Some(CHROME))))
        .collect();
    assert!(matches!(answers[0], Action::Variant { .. }));

    // The same cache with records "auto" but a store that cannot be opened.
    let meta_dir = s.state.join("records");
    std::fs::create_dir_all(&meta_dir).unwrap();
    std::fs::write(meta_dir.join("data.mdb"), b"this is not an LMDB file").unwrap();
    let broken = MetaStore::open_ro(&s.config);
    assert!(broken.is_err(), "a damaged store fails to open");
    let w = Worker::open(s.config.clone()).unwrap();
    assert!(w.records_unavailable().is_some(), "reported, not fatal");
    let d = Decider::<MetaStore, _>::new(&s.config, None, &Fs);
    let with_broken: Vec<Action> = urls.iter().map(|u| d.verified(d.decide_url(u, Some(CHROME)))).collect();
    assert_eq!(with_broken, answers);
    assert_eq!(
        w.batch(RunOptions::default()).unwrap().fresh,
        5,
        "conversion goes on from the files"
    );
}

#[test]
fn policies() {
    // avif: GIF is served as is, without Vary.
    let s = site("avif");
    let w = Worker::open(s.config.clone()).unwrap();
    w.batch(RunOptions::default()).unwrap();
    let d = Decider::new(&s.config, w.meta(), &Fs);
    assert!(matches!(
        d.decide_url("/img/anim.gif", Some(CHROME)),
        Action::Original {
            convert: false,
            vary: false
        }
    ));
    assert!(matches!(
        d.decide_url("/img/photo.jpg", Some(CHROME)),
        Action::Variant {
            format: Format::Avif,
            ..
        }
    ));
    assert_eq!(
        d.decide_url("/img/photo.jpg", Some(WEBP_ONLY)),
        Action::Original {
            convert: false,
            vary: true
        }
    );

    // smallest: both are encoded; the WebP is kept, the AVIF only when it is
    // smaller than the WebP (else it gets a mark). Each client gets the
    // smallest variant it accepts.
    let s = site("smallest");
    let w = Worker::open(s.config.clone()).unwrap();
    w.batch(RunOptions::default()).unwrap();
    let d = Decider::new(&s.config, w.meta(), &Fs);
    let r = w.meta().unwrap().get(&rel("img/photo.jpg")).unwrap().unwrap();
    let webp = r.webp.unwrap().adopted_size().expect("the webp is kept");
    let cache = &s.config.cache_dir;
    assert!(cache.join("img/photo.jpg.webp").exists());
    // The fixture's photo is tiny: whichever way its AVIF went, the files say so.
    match r.avif.unwrap() {
        Outcome::Adopted { size } => {
            assert!(size < webp);
            assert!(cache.join("img/photo.jpg.avif").exists());
            assert!(matches!(
                d.decide_url("/img/photo.jpg", Some(CHROME)),
                Action::Variant {
                    format: Format::Avif,
                    ..
                }
            ));
        }
        Outcome::Rejected { .. } => {
            assert!(!cache.join("img/photo.jpg.avif").exists());
            assert!(cache.join("img/photo.jpg.avif.none").exists());
            assert!(matches!(
                d.decide_url("/img/photo.jpg", Some(CHROME)),
                Action::Variant {
                    format: Format::Webp,
                    ..
                }
            ));
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        d.decide_url("/img/photo.jpg", Some(WEBP_ONLY)),
        Action::Variant {
            format: Format::Webp,
            ..
        }
    ));
    assert!(matches!(
        d.decide_url("/img/anim.gif", Some(CHROME)),
        Action::Variant {
            format: Format::Webp,
            ..
        }
    ));
}

#[test]
fn smallest_drops_an_avif_larger_than_the_webp() {
    // A small flat graphic: the WebP is far smaller than the AVIF, though both
    // are well under the original. Only the WebP may exist, so a rule that
    // tries AVIF first by file existence serves the WebP too.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("html");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::copy(fixtures().join("logo.png"), root.join("logo.png")).unwrap();
    let s = site_with(dir, root, "policy = \"smallest\"\nmin_saving = 0\n");
    let w = Worker::open(s.config.clone()).unwrap();
    let Converted::Done(r) = w.convert(&rel("logo.png")).unwrap() else {
        panic!("not converted")
    };
    let webp = r.webp.as_ref().and_then(Outcome::adopted_size).expect("webp adopted");
    let Some(Outcome::Rejected { size: avif }) = r.avif else {
        panic!("avif should be rejected: {:?}", r.avif)
    };
    assert!(webp < avif, "fixture no longer has WebP < AVIF ({webp} vs {avif})");

    let cache = &s.config.cache_dir;
    let original = FileStat::of(&s.root.join("logo.png")).unwrap();
    assert!(FileStat::of(&cache.join("logo.png.webp")).unwrap().same_time(&original));
    assert!(!cache.join("logo.png.avif").exists());
    let mark = FileStat::of(&cache.join("logo.png.avif.none")).unwrap();
    assert_eq!(mark.size, 0);
    assert!(mark.same_time(&original));

    // Settled for every form: fresh, and served as WebP with or without records.
    assert!(matches!(w.convert(&rel("logo.png")).unwrap(), Converted::Fresh));
    for meta in [w.meta(), None] {
        let d = Decider::new(&s.config, meta, &Fs);
        assert_eq!(
            d.decide_url("/logo.png", Some(CHROME)),
            Action::Variant {
                path: cache.join("logo.png.webp"),
                format: Format::Webp,
                original,
                convert: false
            }
        );
        assert_eq!(
            d.decide_url("/logo.png", Some("image/avif,*/*")),
            Action::Original {
                convert: false,
                vary: true
            }
        );
    }
}

#[test]
fn time_limit_resumes() {
    let s = site("webp");
    let w = Worker::open(s.config.clone()).unwrap();
    let sum = w
        .batch(RunOptions {
            max_duration: Some(Duration::ZERO),
            ..RunOptions::default()
        })
        .unwrap();
    assert!(sum.incomplete && sum.converted == 0, "{sum:?}");
    let sum = w.batch(RunOptions::default()).unwrap();
    assert!(!sum.incomplete && sum.converted == 5, "{sum:?}");
}

#[test]
fn settings_change_and_reset() {
    let s = site("webp");
    let converted;
    {
        let w = Worker::open(s.config.clone()).unwrap();
        let sum = w.batch(RunOptions::default()).unwrap();
        converted = sum.converted;
        for k in w.meta().unwrap().keys().unwrap() {
            let r = w.meta().unwrap().get(&rel(&k)).unwrap().unwrap();
            println!("{k:<24} {} -> {:?}", r.source.size, r.webp);
        }
        let mut other = s.config.clone();
        other.webp.quality = 40.0;
        assert!(imagenext_core::settings::stale_reason(&other).unwrap().is_some());
        assert_eq!(w.stale_reason(), None);
    }
    // A site file inside the cache directory must survive a reset.
    std::fs::write(s.config.cache_dir.join("keep.txt"), "x").unwrap();
    std::fs::copy(fixtures().join("photo.jpg"), s.config.cache_dir.join("keep.jpg")).unwrap();
    let plan = imagenext_worker::reset_plan(&s.config).unwrap();
    assert_eq!(plan.variants + plan.marks, converted);
    assert!(plan.has_settings && plan.locked_by.is_none());
    let removed = reset(&s.config, &Logger::null()).unwrap();
    assert_eq!(removed, converted, "one variant or mark per original (webp policy)");
    assert!(s.config.cache_dir.join("keep.txt").exists());
    assert!(s.config.cache_dir.join("keep.jpg").exists());
    assert!(!s.state.join("settings").exists() && !s.state.join("records").exists());
    assert!(s.root.join("img/photo.jpg").exists(), "originals untouched");
    let w = Worker::open(s.config.clone()).unwrap();
    assert_eq!(
        w.batch(RunOptions::default()).unwrap().converted,
        converted,
        "converted again"
    );
}

#[test]
fn one_run_at_a_time() {
    let s = site("webp");
    let w = Worker::open(s.config.clone()).unwrap();
    let held = lock_site(&s.config, &Logger::null()).unwrap(); // imagenext-watch, say
    let err = w.batch(RunOptions::default()).unwrap_err();
    assert!(err.to_string().contains("another imagenext"), "{err}");
    assert_eq!(err.exit_code(), 3);
    let plan = imagenext_worker::reset_plan(&s.config).unwrap();
    assert!(plan.locked_by.is_some());
    assert_eq!(
        reset(&s.config, &Logger::null()).unwrap_err().exit_code(),
        3,
        "reset waits for nobody either"
    );
    drop(held);
    assert!(w.batch(RunOptions::default()).is_ok());
}

#[cfg(unix)]
#[test]
fn symlink_out_of_root_is_not_published() {
    let s = site("webp");
    let outside = s.root.parent().unwrap().join("secret.jpg");
    std::fs::copy(fixtures().join("photo.jpg"), &outside).unwrap();
    std::os::unix::fs::symlink(&outside, s.root.join("img/link.jpg")).unwrap();
    let w = Worker::open(s.config.clone()).unwrap();
    match w.convert(&rel("img/link.jpg")).unwrap() {
        Converted::Done(r) => {
            assert!(matches!(r.webp, Some(Outcome::Failed { ref reason }) if reason.contains("outside")))
        }
        other => panic!("{other:?}"),
    }
    assert!(!s.config.cache_dir.join("img/link.jpg.webp").exists());
}

#[test]
fn prune_without_records() {
    let s = site("webp");
    let mut off = s.config.clone();
    off.records = imagenext_core::Records::Off;
    off.webp.lossless_png = false; // the flat PNG is rejected lossy: a mark to prune
    let w = Worker::open(off).unwrap();
    w.batch(RunOptions::default()).unwrap();
    let cache = &s.config.cache_dir;
    assert!(cache.join("img/sub/flat.png.webp.none").exists());
    std::fs::remove_file(s.root.join("img/sub/flat.png")).unwrap();
    std::fs::remove_file(s.root.join("img/photo.jpg")).unwrap();
    let sum = w.batch(RunOptions::default()).unwrap();
    assert_eq!(sum.pruned, 2, "{sum:?}");
    assert!(
        !cache.join("img/sub/flat.png.webp.none").exists(),
        "marks are pruned too"
    );
    assert!(!cache.join("img/photo.jpg.webp").exists());
    assert!(cache.join("img/photo.png.webp").exists(), "the rest stays");
}

#[test]
fn state_belongs_to_one_cache() {
    let s = site("webp");
    Worker::open(s.config.clone()).unwrap();
    let mut other = s.config.clone();
    other.cache_dir = s.root.parent().unwrap().join("elsewhere");
    let (log, lines) = Logger::memory(
        "batch",
        imagenext_core::log::LogLevel::Info,
        imagenext_core::log::LogFormat::Json,
    );
    let err = Worker::open_with_log(other, log).err().expect("refused");
    assert!(matches!(err, imagenext_core::Error::StateMismatch { .. }), "{err}");
    assert_eq!(err.exit_code(), 2);
    assert!(lines.lock().unwrap()[0].contains("\"event\":\"state.mismatch\""));
}

#[test]
fn unknown_layout_converts_nothing_until_reset() {
    let s = site("webp");
    Worker::open(s.config.clone()).unwrap();
    let settings = s.state.join("settings");
    let text = std::fs::read_to_string(&settings).unwrap();
    std::fs::write(&settings, text.replace("layout = 3", "layout = 99")).unwrap();
    let err = Worker::open(s.config.clone()).err().expect("refused");
    assert!(matches!(err, imagenext_core::Error::CacheLayout { .. }), "{err}");
    assert_eq!(err.event(), Some("cache.layout"));
    reset(&s.config, &Logger::null()).unwrap();
    let w = Worker::open(s.config.clone()).unwrap();
    assert_eq!(w.batch(RunOptions::default()).unwrap().converted, 5);
}

#[test]
fn low_disk_space_stops_conversions() {
    let s = site("webp");
    let (log, lines) = Logger::memory(
        "batch",
        imagenext_core::log::LogLevel::Info,
        imagenext_core::log::LogFormat::Text,
    );
    let mut w = Worker::open_with_log(s.config.clone(), log).unwrap();
    w.set_disk_guard(imagenext_core::disk::DiskGuard::fake(
        imagenext_core::Size(1 << 30),
        1 << 20,
    ));
    assert_eq!(w.convert_now(&rel("img/photo.jpg")).unwrap(), Converted::DiskLow);
    let sum = w.batch(RunOptions::default()).unwrap();
    assert!(sum.disk_low && !sum.incomplete && sum.converted == 0, "{sum:?}");
    w.disk().set_free(2 << 30);
    assert_eq!(w.batch(RunOptions::default()).unwrap().converted, 5);
    let l = lines.lock().unwrap();
    assert_eq!(
        l.iter().filter(|l| l.contains("disk.low")).count(),
        1,
        "logged once: {l:?}"
    );
    assert_eq!(l.iter().filter(|l| l.contains("disk.ok")).count(), 1);
}

#[cfg(unix)]
#[test]
fn modes_of_what_is_written() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("html");
    std::fs::create_dir_all(root.join("img")).unwrap();
    std::fs::copy(fixtures().join("photo-like.jpg"), root.join("img/photo.jpg")).unwrap();
    let s = site_with(dir, root, "file_mode = \"0640\"\ndir_mode = \"0750\"\n");
    let w = Worker::open(s.config.clone()).unwrap();
    w.batch(RunOptions::default()).unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().mode() & 0o7777;
    assert_eq!(mode(&s.config.cache_dir.join("img/photo.jpg.webp")), 0o640);
    assert_eq!(mode(&s.config.cache_dir.join("img")), 0o750);
    assert_eq!(mode(&s.state), 0o2770);
    assert_eq!(mode(&s.state.join("settings")), 0o660);
    assert_eq!(mode(&s.state.join("records/data.mdb")), 0o660);
    assert_eq!(mode(&s.state.join("records/lock.mdb")), 0o660);
    drop(w);
    // file_mode changed: the next run fixes existing files.
    let mut c = s.config.clone();
    c.file_mode = imagenext_core::Mode(0o644);
    Worker::open(c).unwrap().batch(RunOptions::default()).unwrap();
    assert_eq!(mode(&s.config.cache_dir.join("img/photo.jpg.webp")), 0o644);
}

#[test]
fn logs_the_documented_events() {
    let s = site("webp");
    let (log, lines) = Logger::memory(
        "batch",
        imagenext_core::log::LogLevel::Info,
        imagenext_core::log::LogFormat::Json,
    );
    let w = Worker::open_with_log(s.config.clone(), log).unwrap();
    w.batch(RunOptions::default()).unwrap();
    std::fs::remove_file(s.root.join("img/photo.png")).unwrap();
    w.batch(RunOptions::default()).unwrap();
    let l = lines.lock().unwrap();
    let events: Vec<serde_json::Value> = l.iter().map(|x| serde_json::from_str(x).unwrap()).collect();
    let named = |n: &str| events.iter().filter(|e| e["event"] == n).count();
    assert_eq!(named("run.start"), 2);
    assert_eq!(named("run.summary"), 2);
    assert_eq!(named("convert.done"), 5, "{l:?}");
    assert_eq!(named("prune"), 1);
    let done = events
        .iter()
        .find(|e| e["event"] == "convert.done" && e["path"] == "img/photo.jpg")
        .unwrap();
    assert_eq!(done["format"], "webp");
    assert_eq!(done["outcome"], "adopted");
    assert_eq!(done["form"], "batch");
    assert!(done["bytes_after"].as_u64().unwrap() < done["bytes_before"].as_u64().unwrap());
}

#[cfg(unix)]
#[test]
fn a_dead_runs_lock_is_taken_over() {
    let s = site("webp");
    let (log, lines) = Logger::memory(
        "batch",
        imagenext_core::log::LogLevel::Info,
        imagenext_core::log::LogFormat::Text,
    );
    let w = Worker::open_with_log(s.config.clone(), log).unwrap();
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let pid = child.id();
    child.wait().unwrap();
    std::fs::write(
        s.state.join("worker.lock"),
        format!("pid={pid}\nhost={}\ntoken=dead\n", imagenext_core::lock::hostname()),
    )
    .unwrap();
    assert_eq!(w.batch(RunOptions::default()).unwrap().converted, 5);
    assert!(lines.lock().unwrap().iter().any(|l| l.contains("lock.stale")));
    assert!(!s.state.join("worker.lock").exists(), "released after the run");
}

#[test]
fn stats_from_records_and_files() {
    let s = site("webp");
    let w = Worker::open(s.config.clone()).unwrap();
    w.batch(RunOptions::default()).unwrap();
    let with = w.stats().unwrap();
    assert!(with.from_records);
    assert_eq!(with.originals, 5);
    let files = imagenext_worker::stats(&s.config, None).unwrap();
    assert!(!files.from_records);
    assert_eq!(files.originals, 5);
    assert_eq!(files.adopted, with.adopted);
    assert_eq!(files.bytes_after, with.bytes_after);
}

#[test]
fn state_inside_the_root_is_never_converted() {
    // PHP keeps imagenext/cache and imagenext/.state in the document root.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("html");
    std::fs::create_dir_all(root.join("img")).unwrap();
    std::fs::create_dir_all(root.join("data")).unwrap();
    std::fs::copy(fixtures().join("photo-like.jpg"), root.join("img/photo.jpg")).unwrap();
    std::fs::copy(fixtures().join("photo-like.jpg"), root.join("data/a.jpg")).unwrap();
    let text = "root = \"html\"\ncache_dir = \"html/imagenext/cache\"\nstate_dir = \"html/data\"\nmin_free = \"0\"\n";
    let config = Config::parse(Form::Batch, text, dir.path(), &Platform::current()).unwrap();
    let w = Worker::open(config.clone()).unwrap();
    let sum = w.batch(RunOptions::default()).unwrap();
    assert_eq!(sum.converted, 1, "{sum:?}");
    assert_eq!(w.convert(&rel("data/a.jpg")).unwrap(), Converted::OutOfScope);
}

#[test]
fn config_stale_advice_matches_who_logs_it() {
    use imagenext_core::log::{LogFormat, LogLevel};
    let s = site("webp");
    drop(Worker::open(s.config.clone()).unwrap());
    let mut other = s.config.clone();
    other.webp.quality = 40.0;
    // imagenext-batch leaves the reset to the administrator: it says so.
    let (log, lines) = Logger::memory("batch", LogLevel::Info, LogFormat::Text);
    let w = Worker::open_with_log(other.clone(), log).unwrap();
    assert!(w.stale_reason().is_some());
    drop(w);
    let text = lines.lock().unwrap().join("\n");
    assert!(
        text.contains("config.stale") && text.contains("imagenext-batch reset"),
        "{text}"
    );
    // The converter, watch and server reset by themselves: no advice to run a reset.
    let (log, lines) = Logger::memory("nginx", LogLevel::Info, LogFormat::Text);
    let w = Worker::open_rebuilding(other, log).unwrap();
    assert!(w.stale_reason().is_some(), "the caller still resets");
    let text = lines.lock().unwrap().join("\n");
    assert!(
        text.contains("config.stale") && !text.contains("imagenext-batch reset"),
        "{text}"
    );
    assert!(text.contains("resetting the cache"), "{text}");
}

#[test]
fn smallest_keeps_both_when_the_avif_is_smaller() {
    // A WebP at quality 100 is far larger than the AVIF: both are kept, so a
    // client that accepts AVIF gets the AVIF and a WebP-only client the WebP.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("html");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::copy(fixtures().join("landscape-like.jpg"), root.join("a.jpg")).unwrap();
    let s = site_with(dir, root, "policy = \"smallest\"\nmin_saving = 0\nwebp.quality = 100\n");
    let w = Worker::open(s.config.clone()).unwrap();
    let Converted::Done(r) = w.convert(&rel("a.jpg")).unwrap() else {
        panic!("not converted")
    };
    let webp = r.webp.as_ref().and_then(Outcome::adopted_size).expect("webp adopted");
    let avif = r.avif.as_ref().and_then(Outcome::adopted_size).expect("avif adopted");
    assert!(avif < webp, "fixture no longer has AVIF < WebP ({avif} vs {webp})");
    let cache = &s.config.cache_dir;
    assert!(cache.join("a.jpg.webp").exists() && cache.join("a.jpg.avif").exists());
    assert!(!cache.join("a.jpg.avif.none").exists() && !cache.join("a.jpg.webp.none").exists());
    for meta in [w.meta(), None] {
        let d = Decider::new(&s.config, meta, &Fs);
        assert!(matches!(
            d.decide_url("/a.jpg", Some(CHROME)),
            Action::Variant {
                format: Format::Avif,
                convert: false,
                ..
            }
        ));
        assert!(matches!(
            d.decide_url("/a.jpg", Some(WEBP_ONLY)),
            Action::Variant {
                format: Format::Webp,
                convert: false,
                ..
            }
        ));
    }
}
