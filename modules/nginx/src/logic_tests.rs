use super::*;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use imagenext_core::perms::Perms;
use imagenext_core::platform::Os;
use imagenext_core::{Form, Platform, RelPath};

fn config(pairs: &[(&str, &str)]) -> Config {
    let mut b = BlockInput::default();
    b.input.root = Some("/var/www/html".into());
    for (k, v) in pairs {
        b.input.set(k, v).unwrap();
    }
    Config::from_input(
        Form::NginxModule,
        b.input,
        Path::new("/etc/nginx"),
        &Platform::for_os(Os::Linux),
    )
    .unwrap()
}

/// A fresh directory under the system's temporary directory (no tempfile in this crate).
struct Tmp(PathBuf);
impl Tmp {
    fn new() -> Tmp {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!(
            "ngx-logic-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn req<'a>(ext: &'a [u8], uri: &'a [u8]) -> RequestView<'a> {
    RequestView {
        main: true,
        get_or_head: true,
        extension: ext,
        location_off: false,
        decided: false,
        uri,
    }
}

#[test]
fn which_requests_are_decided() {
    let exts: Vec<Vec<u8>> = ["jpg", "jpeg", "png", "gif"]
        .iter()
        .map(|e| e.as_bytes().to_vec())
        .collect();
    assert!(eligible(&req(b"jpg", b"/a.jpg"), &exts));
    assert!(eligible(&req(b"JPG", b"/a.JPG"), &exts), "case-insensitive");
    assert!(!eligible(&req(b"webp", b"/a.webp"), &exts));
    assert!(!eligible(&req(b"", b"/a"), &exts));
    assert!(!eligible(&req(b"jp", b"/a.jp"), &exts), "no prefix match");
    assert!(!eligible(&req(b"jpg", b"/dir.jpg/"), &exts), "a directory index");
    assert!(
        !eligible(
            &RequestView {
                main: false,
                ..req(b"jpg", b"/a.jpg")
            },
            &exts
        ),
        "subrequest"
    );
    assert!(
        !eligible(
            &RequestView {
                get_or_head: false,
                ..req(b"jpg", b"/a.jpg")
            },
            &exts
        ),
        "POST"
    );
    assert!(
        !eligible(
            &RequestView {
                location_off: true,
                ..req(b"jpg", b"/a.jpg")
            },
            &exts
        ),
        "imagenext off;"
    );
    assert!(
        !eligible(
            &RequestView {
                decided: true,
                ..req(b"jpg", b"/a.jpg")
            },
            &exts
        ),
        "decided once"
    );
    assert!(!eligible(&req(b"jpg", b"/a.jpg"), &[]));
}

#[test]
fn outcomes_and_reasons() {
    assert_eq!(reason_for(true, true), "not-converted-yet");
    assert_eq!(reason_for(true, false), "not-converted-yet");
    assert_eq!(reason_for(false, true), "not-accepted");
    assert_eq!(reason_for(false, false), "rejected");

    assert_eq!(
        original_outcome(true, true, "not-converted-yet"),
        (Decision::OriginalConverting, true, "not-converted-yet")
    );
    assert_eq!(
        original_outcome(true, false, "not-converted-yet"),
        (Decision::Original, false, "disk-low")
    );
    assert_eq!(
        original_outcome(false, false, "rejected"),
        (Decision::Original, false, "rejected")
    );
    assert_eq!(
        original_outcome(true, true, "changed"),
        (Decision::OriginalConverting, true, "changed")
    );

    assert_eq!(
        variant_outcome(Format::Webp, false, true),
        (Decision::VariantWebp, 2, false)
    );
    assert_eq!(
        variant_outcome(Format::Avif, true, true),
        (Decision::VariantAvif, 1, true)
    );
    assert_eq!(
        variant_outcome(Format::Avif, true, false),
        (Decision::VariantAvif, 1, false),
        "short cache even without a converter"
    );

    for c in [None, Some(CacheClass::Short), Some(CacheClass::Long)] {
        assert_eq!(cache_class(cache_code(c)), c);
    }
    assert_eq!(cache_class(9), None);
    assert_eq!(Decision::OriginalConverting.as_str(), "original-converting");
}

#[test]
fn headers_only_on_success_and_by_settings() {
    for s in [200, 206, 304] {
        assert!(status_gets_headers(s), "{s}");
    }
    for s in [301, 302, 400, 403, 404, 416, 500, 502] {
        assert!(!status_gets_headers(s), "{s}");
    }

    let plain = config(&[]);
    assert!(
        response_headers(&plain, Decision::Original, "rejected", false, 2).is_empty(),
        "no Cache-Control by default"
    );
    assert_eq!(
        response_headers(&plain, Decision::VariantWebp, "", true, 2),
        vec![("Vary", "Accept".to_string())]
    );

    let c = config(&[("short_cache", "5s"), ("long_cache", "1d"), ("debug_header", "on")]);
    assert_eq!(
        response_headers(&c, Decision::OriginalConverting, "not-converted-yet", true, 1),
        vec![
            ("Vary", "Accept".to_string()),
            ("Cache-Control", "public, max-age=5".to_string()),
            (
                "X-Imagenext",
                "original; reason=not-converted-yet; converting".to_string()
            ),
        ]
    );
    assert_eq!(
        response_headers(&c, Decision::VariantAvif, "", true, 2),
        vec![
            ("Vary", "Accept".to_string()),
            ("Cache-Control", "public, max-age=86400".to_string()),
            ("X-Imagenext", "variant=avif".to_string()),
        ]
    );
    assert_eq!(
        response_headers(&c, Decision::Original, "rejected", false, 0),
        vec![("X-Imagenext", "original; reason=rejected".to_string())]
    );
}

#[test]
fn slots_are_probed() {
    let t = Tmp::new();
    let mut i = Input::default();
    i.root = Some(t.0.join("root"));
    i.set("cache_dir", &t.0.join("cache").display().to_string()).unwrap();
    i.set("state_dir", &t.0.join("state").display().to_string()).unwrap();
    let cfg = Config::from_input(Form::NginxModule, i, &t.0, &Platform::current()).unwrap();
    let now = SystemTime::now();
    assert_eq!(
        probe_slots(&cfg.state_dir, 1, "img/a.jpg", now),
        Probe::Free,
        "no slots directory"
    );
    let perms = Perms::state(&cfg).unwrap();
    let held = slots::acquire(&cfg.state_dir, 2, &RelPath::parse("img/a.jpg").unwrap(), &perms, now).unwrap();
    assert_eq!(
        probe_slots(&cfg.state_dir, 2, "img/a.jpg", now),
        Probe::AlreadyConverting
    );
    assert_eq!(probe_slots(&cfg.state_dir, 2, "img/b.jpg", now), Probe::Free);
    assert_eq!(probe_slots(&cfg.state_dir, 1, "img/b.jpg", now), Probe::Busy);
    assert_eq!(
        probe_slots(&cfg.state_dir, 0, "img/b.jpg", now),
        Probe::Busy,
        "jobs 0 counts as 1"
    );
    // Not refreshed for 5 minutes: stale, free again.
    let later = now + Duration::from_secs(301);
    assert_eq!(probe_slots(&cfg.state_dir, 1, "img/a.jpg", later), Probe::Free);
    drop(held);
    assert_eq!(probe_slots(&cfg.state_dir, 1, "img/b.jpg", now), Probe::Free);
}

#[test]
fn recent_spawns_are_held_back_briefly() {
    let t0 = Instant::now();
    let mut r = Recent::default();
    let k = Recent::key(b"img/a.jpg", Some((1700000000, 5, 100)));
    assert_ne!(
        k,
        Recent::key(b"img/a.jpg", Some((1700000000, 6, 100))),
        "a replaced original is another key"
    );
    assert_ne!(k, Recent::key(b"img/a.jpg", None));
    assert!(!r.held_back(&k, t0));
    r.started(k.clone(), t0);
    assert!(r.held_back(&k, t0 + Duration::from_millis(1999)));
    assert!(!r.held_back(&k, t0 + RESPAWN_AFTER));
    r.prune(t0 + Duration::from_secs(1));
    assert_eq!(r.len(), 1);
    r.prune(t0 + RESPAWN_AFTER);
    assert!(r.is_empty());
    for n in 0..5000u32 {
        r.started(n.to_be_bytes().to_vec(), t0);
    }
    assert!(r.len() <= 4097, "bounded: {}", r.len());
}

#[test]
fn error_log_lines_lose_time_and_level() {
    let line = "2026-12-16T23:01:19Z INFO  convert.done  img/a.png webp=adopted";
    assert_eq!(
        error_log_line(LogFormat::Text, line),
        "convert.done  img/a.png webp=adopted"
    );
    assert_eq!(error_log_line(LogFormat::Text, "short"), "short");
    assert_eq!(error_log_line(LogFormat::Json, "{\"ts\":1}"), "{\"ts\":1}");
}

#[test]
fn block_settings() {
    let mut b = BlockInput::default();
    b.set(b"policy", &[b"smallest"]).unwrap();
    b.set(b"exclude", &[b"a/**", b"b/**"]).unwrap();
    assert_eq!(b.set(b"policy", &[b"webp"]).unwrap_err(), "\"policy\" is duplicate");
    assert_eq!(b.set(b"jobs", &[b"1", b"2"]).unwrap_err(), "\"jobs\" takes one value");
    assert!(b.set(b"jobs", &[b"lots"]).unwrap_err().contains("jobs"));
    assert_eq!(
        b.set(b"jobs", &[&[0xff]]).unwrap_err(),
        "\"jobs\": the value is not UTF-8"
    );
    // Another form's key is read, then refused when the server's settings are resolved.
    let mut other = BlockInput::default();
    other.set(b"listen", &[b":80"]).unwrap();
    other.input.root = Some("/srv/www".into());
    let e = Config::from_input(
        Form::NginxModule,
        other.input,
        Path::new("/etc/nginx"),
        &Platform::for_os(Os::Linux),
    )
    .unwrap_err();
    assert!(message(&e).contains("listen"), "{e}");
    assert_eq!(
        b.set(b"quality", &[b"80"]).unwrap_err(),
        "unknown setting \"quality\" in imagenext { }"
    );

    assert_eq!(b.open_group(b"webp"), Ok("webp"));
    b.set(b"quality", &[b"75"]).unwrap();
    assert_eq!(
        b.set(b"preset", &[b"fast"]).unwrap_err(),
        "unknown setting \"preset\" in webp { }"
    );
    b.close_group();
    assert_eq!(
        b.open_group(b"webp").unwrap_err(),
        "\"webp\" block is duplicate in imagenext"
    );
    assert_eq!(b.open_group(b"avif"), Ok("avif"));
    b.set(b"preset", &[b"fast"]).unwrap();
    b.close_group();
    assert!(b.open_group(b"jpeg").is_err());

    let mut input = b.input.clone();
    input.root = Some("/srv/www".into());
    let c = Config::from_input(
        Form::NginxModule,
        input,
        Path::new("/etc/nginx"),
        &Platform::for_os(Os::Linux),
    )
    .unwrap();
    assert_eq!(c.exclude, vec!["a/**".to_string(), "b/**".to_string()]);
    assert_eq!(c.cache_dir, Path::new("/var/lib/imagenext/srv-www/cache"));
}

#[test]
fn location_and_roots() {
    assert_eq!(location_value(b"off"), Ok(true));
    assert_eq!(location_value(b"OFF"), Ok(true));
    assert!(location_value(b"on").is_err());
    assert_eq!(merge_off(Some(true), None), Some(true));
    assert_eq!(merge_off(Some(true), Some(false)), Some(false));
    assert_eq!(merge_off(None, None), None);

    let s = |v: Option<&str>| Ok::<_, String>(v.map(String::from));
    assert_eq!(pick_root(s(Some("/srv")), s(Some("/http"))), Ok(Some("/srv".into())));
    assert_eq!(pick_root(s(None), s(Some("/http"))), Ok(Some("/http".into())));
    assert_eq!(pick_root(s(None), s(None)), Ok(None));
    assert!(
        pick_root::<String>(Err("variables".into()), s(Some("/http"))).is_err(),
        "an error is not skipped"
    );
}

#[test]
fn servers_sharing_a_state_directory_must_agree() {
    let a = config(&[("state_dir", "/var/lib/x/state"), ("cache_dir", "/var/lib/x/cache")]);
    let b = config(&[("state_dir", "/var/lib/x/state"), ("cache_dir", "/var/lib/x/cache")]);
    let c = config(&[
        ("state_dir", "/var/lib/x/state"),
        ("cache_dir", "/var/lib/x/cache"),
        ("policy", "avif"),
    ]);
    let d = config(&[]);
    assert_eq!(conflicting_state_dirs(&[&a, &b, &d]), None);
    assert_eq!(conflicting_state_dirs(&[&a, &d, &c]), Some((0, 2)));
}

#[test]
fn busy_slots_still_start_the_converter_for_a_rewritten_original() {
    let t = Tmp::new();
    let root = t.0.join("root");
    let cache = t.0.join("cache");
    std::fs::create_dir_all(root.join("img")).unwrap();
    std::fs::create_dir_all(cache.join("img")).unwrap();
    let mut i = Input::default();
    i.root = Some(root.clone());
    i.set("cache_dir", &cache.display().to_string()).unwrap();
    i.set("state_dir", &t.0.join("state").display().to_string()).unwrap();
    let cfg = Config::from_input(Form::NginxModule, i, &t.0, &Platform::current()).unwrap();
    let now = SystemTime::now();
    let original = root.join("img/a.jpg");
    std::fs::write(&original, b"jpeg").unwrap();
    let set = |p: &Path, secs: u64| {
        let f = std::fs::File::options().write(true).open(p).unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    };
    set(&original, 1_700_000_000);

    assert!(
        !start_when_busy(&cfg, "img/a.jpg", &original, now),
        "never converted: wait for a slot"
    );
    let variant = cache.join("img/a.jpg.webp");
    std::fs::write(&variant, b"webp").unwrap();
    set(&variant, 1_700_000_000);
    assert!(
        !start_when_busy(&cfg, "img/a.jpg", &original, now),
        "current variant: nothing to do"
    );
    // A deploy rewrote the original: another time, the variant is still there.
    set(&original, 1_800_000_000);
    assert!(start_when_busy(&cfg, "img/a.jpg", &original, now));
    // While a converter re-stamps the site, do not start more.
    let perms = Perms::state(&cfg).unwrap();
    std::fs::create_dir_all(&cfg.state_dir).unwrap();
    let held = lock::try_lock(&slots::restamp_lock_path(&cfg.state_dir), None, &perms, now).unwrap();
    assert!(!start_when_busy(&cfg, "img/a.jpg", &original, now));
    drop(held);
    assert!(start_when_busy(&cfg, "img/a.jpg", &original, now));
    assert!(
        !start_when_busy(&cfg, "../a.jpg", &original, now),
        "not a relative path"
    );
    let mut off = cfg.clone();
    off.records = imagenext_core::Records::Off;
    assert!(
        !start_when_busy(&off, "img/a.jpg", &original, now),
        "records off: no digest to compare"
    );
}
