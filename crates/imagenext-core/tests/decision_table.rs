//! The serve decision as a table, with fake files and records.
//!
//! Row IDs (`D..` files, `R..` records) follow the decision table of the docs
//! (reference/http.md, guide/how-it-works.md "files first, records on top").
//! Change a row there, change it here.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use imagenext_core::decide::variant_is_current;
use imagenext_core::platform::Os;
use imagenext_core::{
    Action, CacheClass, Config, Decider, FileStat, Form, Format, MetaRead, Outcome, Platform, Record, RelPath, Stat,
};
use proptest::prelude::*;

const CHROME: &str = "image/avif,image/webp,image/apng,*/*;q=0.8";
const WEBP_ONLY: &str = "image/webp,*/*";
const LEGACY: &str = "image/png,image/*;q=0.8,*/*;q=0.5";

const T: i64 = 1_700_000_000;

fn st(size: u64, mtime: i64, nsec: u32) -> FileStat {
    FileStat {
        size,
        mtime,
        mtime_nsec: nsec,
        inode: None,
        device: None,
    }
}

#[derive(Default)]
struct FakeFs(HashMap<PathBuf, FileStat>);

impl Stat for FakeFs {
    fn stat(&self, p: &Path) -> Option<FileStat> {
        self.0.get(p).copied()
    }
}

enum FakeMeta {
    Records(HashMap<RelPath, Record>),
    Broken,
}

impl MetaRead for FakeMeta {
    fn get(&self, rel: &RelPath) -> imagenext_core::Result<Option<Record>> {
        match self {
            FakeMeta::Records(m) => Ok(m.get(rel).cloned()),
            FakeMeta::Broken => Err(imagenext_core::Error::Meta("MDB_CORRUPTED".into())),
        }
    }
}

fn config(policy: &str, records: &str) -> Config {
    let t = format!(
        "root = \"/r\"\ncache_dir = \"/c\"\nstate_dir = \"/s\"\npolicy = \"{policy}\"\nexclude = [\"private/**\"]\n\
         records = \"{records}\"\nshort_cache = \"5s\"\nlong_cache = \"1d\"\n"
    );
    Config::parse(Form::Batch, &t, Path::new("/"), &Platform::for_os(Os::Linux)).unwrap()
}

/// A site with one original `/r/a.jpg` and whatever else a row adds.
struct Row {
    fs: FakeFs,
    meta: Option<FakeMeta>,
}

impl Row {
    fn new(original: FileStat) -> Row {
        let mut fs = FakeFs::default();
        fs.0.insert("/r/a.jpg".into(), original);
        Row { fs, meta: None }
    }
    fn file(mut self, path: &str, s: FileStat) -> Row {
        self.fs.0.insert(path.into(), s);
        self
    }
    fn record(mut self, r: Record) -> Row {
        let mut m = HashMap::new();
        m.insert(RelPath::parse("a.jpg").unwrap(), r);
        self.meta = Some(FakeMeta::Records(m));
        self
    }
    fn broken_records(mut self) -> Row {
        self.meta = Some(FakeMeta::Broken);
        self
    }
    fn decide(&self, c: &Config, url: &str, accept: &str) -> Action {
        Decider::new(c, self.meta.as_ref(), &self.fs).decide_url(url, Some(accept))
    }
    /// The cache was built with other conversion settings (`config.stale`).
    fn decide_stale(&self, c: &Config, accept: &str) -> Action {
        Decider::new(c, self.meta.as_ref(), &self.fs)
            .with_stale(true)
            .decide_url("/a.jpg", Some(accept))
    }
    /// What an adapter sends after checking the opened variant.
    fn send(&self, c: &Config, accept: &str) -> Action {
        let d = Decider::new(c, self.meta.as_ref(), &self.fs);
        d.verified(d.decide_url("/a.jpg", Some(accept)))
    }
}

fn record(source: FileStat, webp: Option<Outcome>, avif: Option<Outcome>) -> Record {
    Record {
        source,
        webp,
        avif,
        converted_at: 0,
        notes: vec![],
        digest: None,
    }
}

fn variant(f: Format, original: FileStat) -> Action {
    Action::Variant {
        path: PathBuf::from(format!("/c/a.jpg.{}", f.extension())),
        format: f,
        original,
        convert: false,
    }
}

/// A variant sent while the original is converted after the response.
fn variant_converting(f: Format, original: FileStat) -> Action {
    Action::Variant {
        path: PathBuf::from(format!("/c/a.jpg.{}", f.extension())),
        format: f,
        original,
        convert: true,
    }
}

const CONVERT: Action = Action::Original {
    convert: true,
    vary: true,
};
const KEEP_VARY: Action = Action::Original {
    convert: false,
    vary: true,
};
const KEEP_NO_VARY: Action = Action::Original {
    convert: false,
    vary: false,
};

// ---- files only ----------------------------------------------------------

#[test]
fn d01_never_converted() {
    let c = config("webp", "auto");
    let row = Row::new(st(1000, T, 5));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), CONVERT);
    assert_eq!(CONVERT.cache_class(), Some(CacheClass::Short));
}

#[test]
fn d02_current_variant_to_a_client_that_accepts_it() {
    let c = config("webp", "auto");
    let o = st(1000, T, 5);
    let row = Row::new(o).file("/c/a.jpg.webp", st(400, T, 5));
    let a = row.decide(&c, "/a.jpg", WEBP_ONLY);
    assert_eq!(a, variant(Format::Webp, o));
    assert_eq!(a.cache_class(), Some(CacheClass::Long));
    assert_eq!(
        row.decide(&c, "/a.jpg?v=3", CHROME),
        variant(Format::Webp, o),
        "query ignored"
    );
}

#[test]
fn d03_current_variant_to_a_client_that_does_not() {
    let c = config("webp", "auto");
    let row = Row::new(st(1000, T, 5)).file("/c/a.jpg.webp", st(400, T, 5));
    assert_eq!(row.decide(&c, "/a.jpg", LEGACY), KEEP_VARY);
    assert_eq!(KEEP_VARY.cache_class(), Some(CacheClass::Long));
}

#[test]
fn d04_original_replaced_by_a_newer_file() {
    let c = config("webp", "auto");
    let row = Row::new(st(1200, T + 60, 0)).file("/c/a.jpg.webp", st(400, T, 5));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), CONVERT);
}

#[test]
fn d05_original_replaced_by_an_older_file() {
    let c = config("webp", "auto");
    let row = Row::new(st(1200, T - 86_400, 0)).file("/c/a.jpg.webp", st(400, T, 5));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), CONVERT, "equal, not newer");
}

#[test]
fn d06_current_mark() {
    let c = config("webp", "auto");
    let row = Row::new(st(1000, T, 5)).file("/c/a.jpg.webp.none", st(0, T, 5));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), KEEP_NO_VARY, "no Vary, no conversion");
}

#[test]
fn d07_outdated_mark() {
    let c = config("webp", "auto");
    let row = Row::new(st(1000, T + 1, 0)).file("/c/a.jpg.webp.none", st(0, T, 5));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), CONVERT);
}

#[test]
fn d08_smallest_picks_the_smaller_accepted() {
    // The worker keeps only the smaller of two adopted variants, but a cache
    // can still hold both (built by an older worker, or copied in): the
    // Decider picks the smaller one the client accepts.
    let c = config("smallest", "auto");
    let o = st(1000, T, 5);
    let row = Row::new(o)
        .file("/c/a.jpg.webp", st(500, T, 5))
        .file("/c/a.jpg.avif", st(300, T, 5));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), variant(Format::Avif, o));
    assert_eq!(row.decide(&c, "/a.jpg", WEBP_ONLY), variant(Format::Webp, o));
    let row = Row::new(o)
        .file("/c/a.jpg.webp", st(300, T, 5))
        .file("/c/a.jpg.avif", st(500, T, 5));
    assert_eq!(
        row.decide(&c, "/a.jpg", CHROME),
        variant(Format::Webp, o),
        "AVIF can be larger"
    );
}

#[test]
fn d09_smallest_with_one_mark() {
    let c = config("smallest", "auto");
    let o = st(1000, T, 5);
    let row = Row::new(o)
        .file("/c/a.jpg.avif", st(300, T, 5))
        .file("/c/a.jpg.webp.none", st(0, T, 5));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), variant(Format::Avif, o));
    assert_eq!(row.decide(&c, "/a.jpg", WEBP_ONLY), KEEP_VARY);
}

#[test]
fn d14_smallest_with_one_format_not_known_yet() {
    let c = config("smallest", "auto");
    let o = st(1000, T, 5);
    // The WebP exists, the AVIF has neither a variant nor a mark: serve the WebP and
    // make the AVIF after the response; the short cache brings the client back.
    let row = Row::new(o).file("/c/a.jpg.webp", st(500, T, 5));
    let a = row.decide(&c, "/a.jpg", CHROME);
    assert_eq!(a, variant_converting(Format::Webp, o));
    assert_eq!(a.cache_class(), Some(CacheClass::Short));
    assert!(a.converts());
    assert_eq!(row.decide(&c, "/a.jpg", LEGACY), CONVERT);
    // And the other way round.
    let row = Row::new(o).file("/c/a.jpg.avif", st(300, T, 5));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), variant_converting(Format::Avif, o));
    assert_eq!(row.decide(&c, "/a.jpg", WEBP_ONLY), CONVERT);
    // An outdated AVIF counts as not known.
    let row = row
        .file("/c/a.jpg.webp", st(500, T, 5))
        .file("/c/a.jpg.avif", st(300, T - 1, 0));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), variant_converting(Format::Webp, o));
}

#[test]
fn d15_stale_settings() {
    let c = config("webp", "auto");
    let o = st(1000, T, 5);
    // Built with other conversion settings: the existing variant is still served,
    // and the converter is asked for (it resets the cache, then converts).
    let row = Row::new(o).file("/c/a.jpg.webp", st(400, T, 5));
    let a = row.decide_stale(&c, CHROME);
    assert_eq!(a, variant_converting(Format::Webp, o));
    assert_eq!(a.cache_class(), Some(CacheClass::Short));
    assert_eq!(row.decide_stale(&c, LEGACY), CONVERT);
    // A mark of the old settings settles nothing either.
    let row = Row::new(o).file("/c/a.jpg.webp.none", st(0, T, 5));
    assert_eq!(row.decide_stale(&c, CHROME), CONVERT);
    // Not converted at all: as usual.
    assert_eq!(Row::new(o).decide_stale(&c, CHROME), CONVERT);
    // Out of scope stays out of scope.
    let row = Row::new(o);
    let d = Decider::new(&c, row.meta.as_ref(), &row.fs).with_stale(true);
    assert_eq!(d.decide_url("/private/a.jpg", Some(CHROME)), Action::Pass);
}

#[test]
fn d10_d11_d12_not_ours_missing_and_bad() {
    let c = config("webp", "auto");
    let row = Row::new(st(1000, T, 5));
    assert_eq!(row.decide(&c, "/gone.jpg", CHROME), Action::NotFound);
    assert!(matches!(row.decide(&c, "/../a.jpg", CHROME), Action::BadPath(_)));
    assert!(matches!(row.decide(&c, "/a%2f..%2fb.jpg", CHROME), Action::BadPath(_)));
    assert!(matches!(row.decide(&c, "/a\u{1}.jpg", CHROME), Action::BadPath(_)));
    for p in ["/a.txt", "/private/a.jpg", "/.well-known/a.jpg"] {
        assert_eq!(row.decide(&c, p, CHROME), Action::Pass, "{p}");
    }
    assert_eq!(Action::NotFound.cache_class(), None);
}

#[test]
fn d13_whole_second_file_systems() {
    let c = config("webp", "auto");
    let o = st(1000, T, 123_456_789);
    let row = Row::new(o).file("/c/a.jpg.webp", st(400, T, 0));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), variant(Format::Webp, o));
    let row = Row::new(o).file("/c/a.jpg.webp", st(400, T, 999));
    assert_eq!(
        row.decide(&c, "/a.jpg", CHROME),
        CONVERT,
        "both have nanoseconds: they count"
    );
}

// ---- records on top --------------------------------------------------------

#[test]
fn r01_matching_record_decides_without_a_stat_and_is_checked_on_open() {
    let c = config("webp", "auto");
    let o = st(1000, T, 5);
    // The record says adopted; the variant is not even on the fake disk.
    let row = Row::new(o).record(record(o, Some(Outcome::Adopted { size: 400 }), None));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), variant(Format::Webp, o));
    assert_eq!(
        row.send(&c, CHROME),
        Action::stale_variant(),
        "opening it fails: the original"
    );
    let row = row.file("/c/a.jpg.webp", st(400, T, 5));
    assert_eq!(row.send(&c, CHROME), variant(Format::Webp, o));
}

#[test]
fn r02_records_catch_what_the_times_cannot() {
    let c = config("webp", "auto");
    // Replaced with another file of the same time: only the size differs.
    let then = st(1000, T, 5);
    let now = st(1001, T, 5);
    let row = Row::new(now).file("/c/a.jpg.webp", st(400, T, 5)).record(record(
        then,
        Some(Outcome::Adopted { size: 400 }),
        None,
    ));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), CONVERT);
    let off = config("webp", "off");
    assert!(
        matches!(row.decide(&off, "/a.jpg", CHROME), Action::Variant { .. }),
        "files alone cannot see it (documented)"
    );
}

#[test]
fn r03_no_record_falls_back_to_the_files() {
    let c = config("webp", "auto");
    let o = st(1000, T, 5);
    let mut row = Row::new(o).file("/c/a.jpg.webp", st(400, T, 5));
    row.meta = Some(FakeMeta::Records(HashMap::new()));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), variant(Format::Webp, o));
}

#[test]
fn r04_a_store_error_falls_back_to_the_files_and_is_reported() {
    let c = config("webp", "auto");
    let o = st(1000, T, 5);
    let row = Row::new(o).file("/c/a.jpg.webp", st(400, T, 5)).broken_records();
    let d = Decider::new(&c, row.meta.as_ref(), &row.fs);
    let (a, err) = d.decide_reporting(&RelPath::parse("a.jpg").unwrap(), Some(CHROME));
    assert_eq!(a, variant(Format::Webp, o), "not 'everything is the original'");
    assert!(err.unwrap().to_string().contains("MDB_CORRUPTED"));
}

#[test]
fn r05_records_off_ignores_the_store() {
    let c = config("webp", "off");
    let o = st(1000, T, 5);
    let row = Row::new(o)
        .file("/c/a.jpg.webp", st(400, T, 5))
        .record(record(st(1, 1, 0), None, None));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), variant(Format::Webp, o));
}

#[test]
fn r06_policy_widened_since_the_record() {
    let c = config("smallest", "auto");
    let o = st(1000, T, 5);
    let row = Row::new(o).record(record(o, Some(Outcome::Adopted { size: 400 }), None));
    // The WebP is served, and the AVIF the record does not know is made after the response.
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), variant_converting(Format::Webp, o));
    assert_eq!(row.decide(&c, "/a.jpg", "image/avif"), CONVERT);
}

#[test]
fn r09_stale_settings_with_records() {
    let c = config("webp", "auto");
    let o = st(1000, T, 5);
    let row = Row::new(o).record(record(o, Some(Outcome::Adopted { size: 400 }), None));
    assert_eq!(row.decide_stale(&c, CHROME), variant_converting(Format::Webp, o));
    let row = Row::new(o).record(record(o, Some(Outcome::Rejected { size: 990 }), None));
    assert_eq!(row.decide_stale(&c, CHROME), CONVERT);
}

#[test]
fn r07_a_wrong_record_never_serves_an_old_variant() {
    let c = config("webp", "auto");
    let o = st(1000, T, 5);
    // Damaged store: a record that matches, but the variant on disk is old.
    let row = Row::new(o).file("/c/a.jpg.webp", st(400, T - 100, 0)).record(record(
        o,
        Some(Outcome::Adopted { size: 400 }),
        None,
    ));
    assert_eq!(row.send(&c, CHROME), Action::stale_variant());
}

#[test]
fn r08_outcomes_without_a_variant() {
    let c = config("webp", "auto");
    let o = st(1000, T, 5);
    for out in [
        Outcome::Rejected { size: 990 },
        Outcome::Unsupported { reason: "x".into() },
        Outcome::Failed { reason: "x".into() },
    ] {
        let row = Row::new(o).record(record(o, Some(out.clone()), None));
        assert_eq!(row.decide(&c, "/a.jpg", CHROME), KEEP_NO_VARY, "{out:?}");
    }
}

// ---- invariants --------------------------------------------------------------

#[derive(Debug, Clone)]
enum Store {
    None,
    Empty,
    Matching,
    Mismatching,
    Broken,
}

fn arb_time() -> impl Strategy<Value = (i64, u32)> {
    (
        prop_oneof![Just(T), Just(T + 1), Just(T - 1)],
        prop_oneof![Just(0u32), Just(5u32), Just(7u32)],
    )
}

proptest! {
    /// Whatever the records say, an adapter never sends a variant whose time
    /// differs from the original's.
    #[test]
    fn never_an_old_variant(
        policy in prop_oneof![Just("webp"), Just("avif"), Just("smallest")],
        records in prop_oneof![Just("auto"), Just("off")],
        accept in prop_oneof![Just(CHROME), Just(WEBP_ONLY), Just(LEGACY), Just("image/avif")],
        (om, on) in arb_time(),
        webp in proptest::option::of(arb_time()),
        avif in proptest::option::of(arb_time()),
        webp_mark in proptest::option::of(arb_time()),
        store in prop_oneof![Just(Store::None), Just(Store::Empty), Just(Store::Matching), Just(Store::Mismatching), Just(Store::Broken)],
        adopted_in_record in any::<bool>(),
    ) {
        let c = config(policy, records);
        let o = st(1000, om, on);
        let mut row = Row::new(o);
        if let Some((m, n)) = webp { row = row.file("/c/a.jpg.webp", st(400, m, n)); }
        if let Some((m, n)) = avif { row = row.file("/c/a.jpg.avif", st(300, m, n)); }
        if let Some((m, n)) = webp_mark { row = row.file("/c/a.jpg.webp.none", st(0, m, n)); }
        let outcome = || if adopted_in_record { Some(Outcome::Adopted { size: 400 }) } else { Some(Outcome::Rejected { size: 990 }) };
        row = match store {
            Store::None => row,
            Store::Empty => { let mut r = row; r.meta = Some(FakeMeta::Records(HashMap::new())); r }
            Store::Matching => row.record(record(o, outcome(), outcome())),
            Store::Mismatching => row.record(record(st(999, om, on), outcome(), outcome())),
            Store::Broken => row.broken_records(),
        };
        let sent = row.send(&c, accept);
        if let Action::Variant { path, original, .. } = &sent {
            let on_disk = row.fs.stat(path).expect("a sent variant exists");
            prop_assert!(variant_is_current(&on_disk, original));
            prop_assert!(on_disk.same_time(&o));
        }
    }

    /// Records only make the decision more precise: without them, broken or
    /// absent, the answer is the same as with files alone.
    #[test]
    fn no_records_is_files_alone(
        accept in prop_oneof![Just(CHROME), Just(WEBP_ONLY), Just(LEGACY)],
        (om, on) in arb_time(),
        webp in proptest::option::of(arb_time()),
        webp_mark in proptest::option::of(arb_time()),
    ) {
        let o = st(1000, om, on);
        let mut row = Row::new(o);
        if let Some((m, n)) = webp { row = row.file("/c/a.jpg.webp", st(400, m, n)); }
        if let Some((m, n)) = webp_mark { row = row.file("/c/a.jpg.webp.none", st(0, m, n)); }
        let files = row.decide(&config("webp", "off"), "/a.jpg", accept);
        prop_assert_eq!(&row.decide(&config("webp", "auto"), "/a.jpg", accept), &files);
        let broken = row.broken_records();
        prop_assert_eq!(&broken.decide(&config("webp", "auto"), "/a.jpg", accept), &files);
    }

    /// No path leaves the root or the cache.
    #[test]
    fn paths_stay_inside(segments in proptest::collection::vec("[a-zA-Z0-9._%/\\\\-]{0,8}", 1..5)) {
        let url = format!("/{}.jpg", segments.join("/"));
        if let Ok(rel) = RelPath::from_url_path(&url) {
            let src = rel.source_path(Path::new("/r"));
            prop_assert!(src.starts_with("/r"));
            prop_assert!(!src.components().any(|c| matches!(c, std::path::Component::ParentDir)));
            prop_assert!(rel.variant_path(Path::new("/c"), Format::Webp).starts_with("/c"));
        }
    }
}

#[test]
fn r03_a_record_of_another_time_defers_to_the_files() {
    let c = config("webp", "auto");
    // Replaced, then converted by a converter that could not write its record
    // (the store failed for it): the variant has the new time, the record the old.
    let then = st(1000, T, 5);
    let now = st(900, T + 60, 5);
    let row = Row::new(now).file("/c/a.jpg.webp", st(300, T + 60, 5)).record(record(
        then,
        Some(Outcome::Adopted { size: 400 }),
        None,
    ));
    assert!(matches!(row.decide(&c, "/a.jpg", CHROME), Action::Variant { .. }));
    // Without a current variant the files say: convert.
    let row = Row::new(now).record(record(then, Some(Outcome::Adopted { size: 400 }), None));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), CONVERT);
}

// ---- adapters and policies ---------------------------------------------------

#[test]
fn decide_file_maps_what_the_host_server_resolved() {
    let c = config("webp", "auto");
    let o = st(1000, T, 5);
    let row = Row::new(o).file("/c/a.jpg.webp", st(400, T, 5));
    let d = Decider::new(&c, row.meta.as_ref(), &row.fs);
    assert_eq!(
        d.decide_file(Path::new("/r/a.jpg"), Some(CHROME)),
        variant(Format::Webp, o)
    );
    assert_eq!(
        d.decide_file(Path::new("/r/./a.jpg"), Some(CHROME)),
        variant(Format::Webp, o)
    );
    // Another document root (an alias): not ours, pass without a stat.
    assert_eq!(d.decide_file(Path::new("/other/a.jpg"), Some(CHROME)), Action::Pass);
    assert!(matches!(
        d.decide_file(Path::new("/r/x/../a.jpg"), Some(CHROME)),
        Action::BadPath(imagenext_core::PathError::Traversal)
    ));
    assert_eq!(d.decide_file(Path::new("/r/b.jpg"), Some(CHROME)), Action::NotFound);
    // The root itself.
    assert!(matches!(
        d.decide_file(Path::new("/r"), Some(CHROME)),
        Action::BadPath(_)
    ));
}

#[test]
fn a_shared_scope_decides_like_a_fresh_one() {
    let c = config("smallest", "auto");
    let o = st(1000, T, 5);
    let row = Row::new(o).file("/c/a.jpg.webp", st(500, T, 5));
    let scope = imagenext_core::Scope::new(&c);
    let mut shared = Decider::with_scope(&c, row.meta.as_ref(), &row.fs, &scope);
    let fresh = Decider::new(&c, row.meta.as_ref(), &row.fs);
    for url in ["/a.jpg", "/private/a.jpg", "/x.gif", "/a.txt", "/../a.jpg"] {
        for accept in [CHROME, WEBP_ONLY, LEGACY] {
            assert_eq!(
                shared.decide_url(url, Some(accept)),
                fresh.decide_url(url, Some(accept)),
                "{url} {accept}"
            );
        }
    }
    // A kept decider follows the settings file.
    let row = Row::new(o)
        .file("/c/a.jpg.webp", st(500, T, 5))
        .file("/c/a.jpg.avif.none", st(0, T, 5));
    let mut kept = Decider::with_scope(&c, row.meta.as_ref(), &row.fs, &scope);
    assert_eq!(kept.decide_url("/a.jpg", Some(CHROME)), variant(Format::Webp, o));
    kept.set_stale(true);
    assert_eq!(
        kept.decide_url("/a.jpg", Some(CHROME)),
        variant_converting(Format::Webp, o)
    );
    kept.set_stale(false);
    assert_eq!(kept.decide_url("/a.jpg", Some(CHROME)), variant(Format::Webp, o));
    shared.set_stale(true);
    assert!(shared.is_candidate(&RelPath::parse("a.JPG").unwrap()));
    assert!(!shared.is_candidate(&RelPath::parse("private/a.jpg").unwrap()));
}

#[test]
fn avif_policy_serves_avif_only() {
    let c = config("avif", "auto");
    let o = st(1000, T, 5);
    let row = Row::new(o)
        .file("/c/a.jpg.avif", st(300, T, 5))
        .file("/c/a.jpg.webp", st(200, T, 5));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), variant(Format::Avif, o));
    // A WebP left from an older policy is ignored, even when smaller.
    assert_eq!(row.decide(&c, "/a.jpg", WEBP_ONLY), KEEP_VARY);
    let row = Row::new(o).file("/c/a.jpg.avif.none", st(0, T, 5));
    assert_eq!(
        row.decide(&c, "/a.jpg", CHROME),
        KEEP_NO_VARY,
        "a mark only: nobody gets a variant"
    );
}

#[test]
fn accept_with_q_zero_refuses_a_format() {
    let c = config("smallest", "auto");
    let o = st(1000, T, 5);
    let row = Row::new(o)
        .file("/c/a.jpg.avif", st(300, T, 5))
        .file("/c/a.jpg.webp", st(500, T, 5));
    assert_eq!(
        row.decide(&c, "/a.jpg", "image/avif;q=0,image/webp,*/*"),
        variant(Format::Webp, o)
    );
    assert_eq!(row.decide(&c, "/a.jpg", "image/avif;q=0,image/webp;q=0"), KEEP_VARY);
    assert_eq!(row.decide(&c, "/a.jpg", "image/*"), KEEP_VARY, "wildcards do not count");
    let none = Decider::new(&c, row.meta.as_ref(), &row.fs).decide_url("/a.jpg", None);
    assert_eq!(none, KEEP_VARY, "no Accept header at all");
}

#[test]
fn smallest_tie_serves_avif() {
    let c = config("smallest", "auto");
    let o = st(1000, T, 5);
    let row = Row::new(o)
        .file("/c/a.jpg.avif", st(400, T, 5))
        .file("/c/a.jpg.webp", st(400, T, 5));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), variant(Format::Avif, o));
}

#[test]
fn records_decide_per_format_and_by_size() {
    let c = config("smallest", "auto");
    let o = st(1000, T, 5);
    let row = Row::new(o).record(record(
        o,
        Some(Outcome::Adopted { size: 500 }),
        Some(Outcome::Adopted { size: 300 }),
    ));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), variant(Format::Avif, o));
    assert_eq!(row.decide(&c, "/a.jpg", WEBP_ONLY), variant(Format::Webp, o));
    assert_eq!(row.decide(&c, "/a.jpg", LEGACY), KEEP_VARY);
    // The AVIF not decided yet in the record: WebP now, convert after.
    let row = Row::new(o).record(record(o, Some(Outcome::Adopted { size: 500 }), None));
    assert_eq!(row.decide(&c, "/a.jpg", CHROME), variant_converting(Format::Webp, o));
}
