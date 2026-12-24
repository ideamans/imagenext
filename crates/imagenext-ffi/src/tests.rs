use super::*;
use std::fs;

fn c(s: &str) -> CString {
    CString::new(s).unwrap()
}

struct Site(*mut inx_site);
impl Drop for Site {
    fn drop(&mut self) {
        unsafe { inx_site_free(self.0) }
    }
}

fn site(dir: &Path, pairs: &[(&str, &str)]) -> Result<Site, String> {
    let paths = [("cache_dir", dir.join("cache")), ("state_dir", dir.join("state"))];
    let pk: Vec<CString> = paths
        .iter()
        .flat_map(|(k, v)| [c(k), c(&v.display().to_string())])
        .collect();
    let pp: Vec<*const c_char> = pk.iter().map(|s| s.as_ptr()).collect();
    let dk: Vec<CString> = pairs.iter().flat_map(|(k, v)| [c(k), c(v)]).collect();
    let dp: Vec<*const c_char> = dk.iter().map(|s| s.as_ptr()).collect();
    let root = c(&dir.join("root").display().to_string());
    let mut err = std::ptr::null_mut();
    let s = unsafe {
        inx_site_new(
            pp.as_ptr(),
            paths.len(),
            dp.as_ptr(),
            pairs.len(),
            root.as_ptr(),
            c("/").as_ptr(),
            None,
            std::ptr::null_mut(),
            &mut err,
        )
    };
    if s.is_null() {
        let m = unsafe { CStr::from_ptr(err).to_string_lossy().into_owned() };
        unsafe { inx_string_free(err) };
        return Err(m);
    }
    Ok(Site(s))
}

fn decide(s: &Site, file: &Path, accept: &str) -> (c_int, c_int, String, Option<String>) {
    let f = c(&file.display().to_string());
    let a = c(accept);
    unsafe {
        let d = inx_decide(s.0, f.as_ptr(), a.as_ptr());
        let r = (
            (*d).action,
            (*d).convert,
            CStr::from_ptr((*d).note).to_string_lossy().into_owned(),
            (!(*d).variant_path.is_null()).then(|| CStr::from_ptr((*d).variant_path).to_string_lossy().into_owned()),
        );
        inx_decision_free(d);
        r
    }
}

#[test]
fn directives_follow_the_keys() {
    let names: Vec<String> = (0..inx_directive_count())
        .map(|i| unsafe {
            CStr::from_ptr((*inx_directive_at(i)).name)
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    for n in [
        "ImageNextPolicy",
        "ImageNextWebpQuality",
        "ImageNextCacheDir",
        "ImageNextRecordsMaxReaders",
    ] {
        assert!(names.contains(&n.to_string()), "{n}");
    }
    for n in ["ImageNextInventory", "ImageNextListen", "ImageNextAdminTokenSha256"] {
        assert!(!names.contains(&n.to_string()), "{n}");
    }
}

#[test]
fn values_are_checked() {
    unsafe {
        assert!(inx_check_value(c("policy").as_ptr(), c("webp").as_ptr()).is_null());
        let e = inx_check_value(c("policy").as_ptr(), c("jpeg").as_ptr());
        assert!(!e.is_null());
        inx_string_free(e);
        let e = inx_check_value(c("short_cache").as_ptr(), c("5 parsecs").as_ptr());
        assert!(!e.is_null());
        inx_string_free(e);
    }
    let dir = tempfile::tempdir().unwrap();
    assert!(site(dir.path(), &[("min_saving", "2")])
        .err()
        .unwrap()
        .contains("min_saving"));
}

#[test]
fn first_original_then_variant_and_stale_on_open() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(root.join("img")).unwrap();
    let orig = root.join("img/a.jpg");
    fs::write(&orig, b"jpeg").unwrap();
    let s = site(dir.path(), &[("min_free", "0"), ("records", "off")]).unwrap();

    assert_eq!(decide(&s, Path::new("/elsewhere/a.jpg"), "image/webp").2, "pass");
    let (a, conv, note, _) = decide(&s, &orig, "image/webp");
    assert_eq!((a, conv, note.as_str()), (INX_ORIGINAL, 1, "original-converting"));

    // A variant with the original's time.
    let v = dir.path().join("cache/img/a.jpg.webp");
    fs::create_dir_all(v.parent().unwrap()).unwrap();
    fs::write(&v, b"webp").unwrap();
    let t = fs::metadata(&orig).unwrap().modified().unwrap();
    fs::File::options()
        .write(true)
        .open(&v)
        .unwrap()
        .set_modified(t)
        .unwrap();
    let (a, _, note, path) = decide(&s, &orig, "image/avif,image/webp,*/*");
    assert_eq!((a, note.as_str()), (INX_VARIANT, "variant-webp"));
    assert_eq!(path.unwrap(), v.display().to_string());
    assert_eq!(decide(&s, &orig, "image/png,*/*").2, "original");

    // Opened, but replaced in between: the fstat check sends the original.
    unsafe {
        let f = c(&orig.display().to_string());
        let d = inx_decide(s.0, f.as_ptr(), c("image/webp").as_ptr());
        assert_eq!((*d).action, INX_VARIANT);
        fs::File::options()
            .write(true)
            .open(&v)
            .unwrap()
            .set_modified(t + Duration::from_secs(5))
            .unwrap();
        let file = fs::File::open(&v).unwrap();
        use std::os::fd::AsRawFd;
        assert_eq!(inx_decision_verify_fd(d, file.as_raw_fd()), 0);
        assert_eq!((*d).action, INX_ORIGINAL);
        assert_eq!((*d).convert, 1);
        inx_decision_free(d);
    }
}

#[test]
fn htaccess_settings_derive_a_site() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("root")).unwrap();
    let s = site(dir.path(), &[]).unwrap();
    let kv = [c("policy"), c("avif")];
    let p: Vec<*const c_char> = kv.iter().map(|x| x.as_ptr()).collect();
    let mut err = std::ptr::null_mut();
    let d1 = unsafe { inx_site_derive(s.0, p.as_ptr(), 1, &mut err) };
    let d2 = unsafe { inx_site_derive(s.0, p.as_ptr(), 1, &mut err) };
    assert!(!d1.is_null());
    assert_eq!(d1, d2, "built once");
    let bad = [c("jobs"), c("many")];
    let p: Vec<*const c_char> = bad.iter().map(|x| x.as_ptr()).collect();
    let d3 = unsafe { inx_site_derive(s.0, p.as_ptr(), 1, &mut err) };
    assert!(d3.is_null());
    unsafe { inx_string_free(err) };
}

// ---------------------------------------------------------------------------
// The C contract: NULL, non-UTF-8, ownership, merge order, headers, skips, threads.

fn site_with(dir: &Path, paths: &[(&str, String)], pairs: &[(&str, &str)], docroot: &str) -> Result<Site, String> {
    let pk: Vec<CString> = paths.iter().flat_map(|(k, v)| [c(k), c(v)]).collect();
    let pp: Vec<*const c_char> = pk.iter().map(|s| s.as_ptr()).collect();
    let dk: Vec<CString> = pairs.iter().flat_map(|(k, v)| [c(k), c(v)]).collect();
    let dp: Vec<*const c_char> = dk.iter().map(|s| s.as_ptr()).collect();
    let root = c(docroot);
    let base = c(&dir.display().to_string());
    let mut err = std::ptr::null_mut();
    let s = unsafe {
        inx_site_new(
            pp.as_ptr(),
            paths.len(),
            dp.as_ptr(),
            pairs.len(),
            root.as_ptr(),
            base.as_ptr(),
            None,
            std::ptr::null_mut(),
            &mut err,
        )
    };
    if s.is_null() {
        let m = unsafe { CStr::from_ptr(err).to_string_lossy().into_owned() };
        unsafe { inx_string_free(err) };
        return Err(m);
    }
    Ok(Site(s))
}

fn get(f: unsafe extern "C" fn(*const inx_site) -> *const c_char, s: &Site) -> String {
    unsafe { CStr::from_ptr(f(s.0)).to_string_lossy().into_owned() }
}

/// Everything a decision carries, as Rust values.
#[derive(Debug, PartialEq)]
struct D {
    action: c_int,
    convert: c_int,
    vary: c_int,
    content_type: Option<String>,
    cache_control: Option<String>,
    debug: Option<String>,
    note: String,
}

unsafe fn opt(p: *const c_char) -> Option<String> {
    (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
}

fn decide_all(s: *const inx_site, file: Option<&[u8]>, accept: Option<&str>) -> D {
    let f = file.map(|b| CString::new(b).unwrap());
    let a = accept.map(c);
    unsafe {
        let d = inx_decide(
            s,
            f.as_ref().map_or(std::ptr::null(), |x| x.as_ptr()),
            a.as_ref().map_or(std::ptr::null(), |x| x.as_ptr()),
        );
        assert!(!d.is_null(), "inx_decide never returns NULL");
        let r = D {
            action: (*d).action,
            convert: (*d).convert,
            vary: (*d).vary,
            content_type: opt((*d).content_type),
            cache_control: opt((*d).cache_control),
            debug: opt((*d).debug_header),
            note: CStr::from_ptr((*d).note).to_string_lossy().into_owned(),
        };
        inx_decision_free(d);
        r
    }
}

fn file_bytes(p: &Path) -> Vec<u8> {
    p.display().to_string().into_bytes()
}

/// A site under `dir` with root/img/a.jpg (100 bytes) and these settings.
fn fixture(dir: &Path, pairs: &[(&str, &str)]) -> (Site, PathBuf) {
    let root = dir.join("root");
    fs::create_dir_all(root.join("img")).unwrap();
    let orig = root.join("img/a.jpg");
    fs::write(&orig, [0u8; 100]).unwrap();
    let mut all = vec![("min_free", "0"), ("records", "off")];
    all.extend_from_slice(pairs);
    (site(dir, &all).unwrap(), orig)
}

fn variant(dir: &Path, orig: &Path, ext: &str, len: usize) -> PathBuf {
    let v = dir.join(format!("cache/img/a.jpg.{ext}"));
    fs::create_dir_all(v.parent().unwrap()).unwrap();
    fs::write(&v, vec![0u8; len]).unwrap();
    let t = fs::metadata(orig).unwrap().modified().unwrap();
    fs::File::options()
        .write(true)
        .open(&v)
        .unwrap()
        .set_modified(t)
        .unwrap();
    v
}

#[test]
fn null_pointers_are_refused_not_dereferenced() {
    let dir = tempfile::tempdir().unwrap();
    unsafe {
        let e = inx_check_value(std::ptr::null(), std::ptr::null());
        assert!(!e.is_null());
        inx_string_free(e);
        inx_string_free(std::ptr::null_mut());

        // A NULL array with a count, and a NULL key inside one.
        let mut err = std::ptr::null_mut();
        let s = inx_site_new(
            std::ptr::null(),
            1,
            std::ptr::null(),
            0,
            std::ptr::null(),
            std::ptr::null(),
            None,
            std::ptr::null_mut(),
            &mut err,
        );
        assert!(s.is_null());
        assert!(CStr::from_ptr(err).to_string_lossy().contains("NULL"));
        inx_string_free(err);
        let kv = [std::ptr::null(), c("x").into_raw() as *const c_char];
        let mut err = std::ptr::null_mut();
        let s = inx_site_new(
            kv.as_ptr(),
            1,
            std::ptr::null(),
            0,
            std::ptr::null(),
            std::ptr::null(),
            None,
            std::ptr::null_mut(),
            &mut err,
        );
        drop(CString::from_raw(kv[1] as *mut c_char));
        assert!(s.is_null());
        inx_string_free(err);
        // `err` itself may be NULL.
        let s = inx_site_new(
            std::ptr::null(),
            3,
            std::ptr::null(),
            0,
            std::ptr::null(),
            std::ptr::null(),
            None,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        assert!(s.is_null());

        inx_site_free(std::ptr::null_mut());
        assert!(inx_site_derive(std::ptr::null(), std::ptr::null(), 0, std::ptr::null_mut()).is_null());
        assert!(inx_site_extensions(std::ptr::null()).is_null());
        assert!(inx_site_effective_path(std::ptr::null()).is_null());
        assert!(inx_site_name(std::ptr::null()).is_null());
        assert!(inx_site_root(std::ptr::null()).is_null());
        assert!(inx_site_cache_dir(std::ptr::null()).is_null());
        assert!(inx_site_state_dir(std::ptr::null()).is_null());
        assert_eq!(
            inx_site_prepare(std::ptr::null(), std::ptr::null(), std::ptr::null_mut()),
            -1
        );
        assert_eq!(inx_site_stale(std::ptr::null()), 0);
        assert_eq!(inx_site_before_spawn(std::ptr::null()), 0);
        inx_site_log_spawn_failed(std::ptr::null(), std::ptr::null());
        inx_site_flush_log(std::ptr::null());
        assert_eq!(inx_decision_verify_fd(std::ptr::null_mut(), 0), 0);
        inx_decision_free(std::ptr::null_mut());
    }
    // No site, no file name: "pass".
    let d = decide_all(std::ptr::null(), None, None);
    assert_eq!((d.action, d.note.as_str()), (INX_PASS, "pass"));
    let (s, _) = fixture(dir.path(), &[]);
    let d = decide_all(s.0, None, Some("image/webp"));
    assert_eq!((d.action, d.note.as_str(), d.debug), (INX_PASS, "pass", None));
    unsafe {
        let d = inx_decide(s.0, std::ptr::null(), std::ptr::null());
        // derive with NULL pairs and no count is the site with no .htaccess settings.
        let mut err = std::ptr::null_mut();
        assert!(!inx_site_derive(s.0, std::ptr::null(), 0, &mut err).is_null());
        inx_site_log_spawn_failed(s.0, std::ptr::null());
        inx_decision_free(d);
    }
}

#[test]
fn directive_table_is_complete_and_stable() {
    let n = inx_directive_count();
    assert!(n > 10 && n < 96, "mod_imagenext has room for 96: {n}");
    assert!(inx_directive_at(n).is_null());
    assert!(inx_directive_at(usize::MAX).is_null());
    let mut seen = std::collections::HashSet::new();
    for i in 0..n {
        let d = unsafe { &*inx_directive_at(i) };
        let (name, key, help) = unsafe {
            (
                CStr::from_ptr(d.name).to_str().unwrap(),
                CStr::from_ptr(d.key).to_str().unwrap(),
                CStr::from_ptr(d.help).to_str().unwrap(),
            )
        };
        assert!(name.starts_with("ImageNext") && name.len() > 9, "{name}");
        assert!(seen.insert(name.to_string()), "duplicate {name}");
        assert!(help.contains(key));
        assert_eq!(inx_directive_at(i), inx_directive_at(i), "stable pointers");
        let list = ["extensions", "exclude"].contains(&key);
        assert_eq!(d.list != 0, list, "{key}");
        let server_only = [
            "root",
            "cache_dir",
            "state_dir",
            "group",
            "file_mode",
            "dir_mode",
            "jobs",
            "avif.threads",
            "max_pixels",
            "max_frames",
            "max_size",
            "min_free",
            "records",
            "records_map_size_mb",
            "records_max_readers",
            "compare_inode",
            "log.level",
            "log.format",
            "log.file",
            "log.max_size_mb",
            "log.keep",
        ]
        .contains(&key);
        assert_eq!(d.server_only != 0, server_only, "{key}");
    }
    assert!(seen.contains("ImageNextLogFile") && seen.contains("ImageNextShortCache"));
}

#[test]
fn values_and_paths_that_are_not_utf8() {
    let dir = tempfile::tempdir().unwrap();
    let (s, orig) = fixture(dir.path(), &[]);
    unsafe {
        let bad = CString::new(vec![0xff, 0xfe]).unwrap();
        let e = inx_check_value(c("policy").as_ptr(), bad.as_ptr());
        assert!(CStr::from_ptr(e).to_string_lossy().contains("UTF-8"));
        inx_string_free(e);
        let kv = [c("policy"), bad.clone()];
        let p: Vec<*const c_char> = kv.iter().map(|x| x.as_ptr()).collect();
        let mut err = std::ptr::null_mut();
        assert!(inx_site_derive(s.0, p.as_ptr(), 1, &mut err).is_null());
        assert!(CStr::from_ptr(err)
            .to_string_lossy()
            .contains("policy: the value is not UTF-8"));
        inx_string_free(err);
    }
    // A file name Apache mapped that is not UTF-8: passed to Apache untouched.
    let mut f = file_bytes(&orig.parent().unwrap().join("x"));
    f.extend_from_slice(&[0xff, b'.', b'j', b'p', b'g']);
    assert_eq!(decide_all(s.0, Some(&f), Some("image/webp")).action, INX_PASS);
    // A value with an interior NUL cannot reach us from C; the message drops NULs.
    assert_eq!(cstring("a\0b").to_bytes(), b"ab");
}

#[test]
fn settings_merge_in_order_and_paths_resolve() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("www")).unwrap();
    let www = dir.path().join("www").display().to_string();
    // Later pairs win (Apache's merge order: server, virtual host, directory).
    let s = site_with(
        dir.path(),
        &[("cache_dir", "c".into()), ("state_dir", "s".into())],
        &[("extensions", "jpg"), ("extensions", "PNG GIF")],
        &format!("{www}/"),
    )
    .unwrap();
    assert_eq!(get(inx_site_extensions, &s), "png gif");
    assert_eq!(get(inx_site_root, &s), www, "the document root, without the slash");
    assert_eq!(
        get(inx_site_cache_dir, &s),
        dir.path().join("c").display().to_string(),
        "relative to base"
    );
    assert_eq!(
        get(inx_site_effective_path, &s),
        dir.path().join("s/effective.toml").display().to_string()
    );
    // ImageNextRoot wins over the document root.
    let other = dir.path().join("other");
    fs::create_dir_all(&other).unwrap();
    let s = site_with(
        dir.path(),
        &[
            ("root", other.display().to_string()),
            ("cache_dir", "c".into()),
            ("state_dir", "s".into()),
        ],
        &[],
        &www,
    )
    .unwrap();
    assert_eq!(get(inx_site_root, &s), other.display().to_string());
    assert!(!get(inx_site_name, &s).is_empty());
    // Directive names in messages (what configtest prints).
    let e = site_with(
        dir.path(),
        &[("cache_dir", "c".into()), ("state_dir", "s".into())],
        &[("jobs", "lots")],
        &www,
    )
    .err()
    .unwrap();
    assert!(e.starts_with("ImageNextJobs: "), "{e}");
    // A path setting of another form is refused.
    let e = site_with(
        dir.path(),
        &[("cache_dir", "c".into()), ("state_dir", "s".into())],
        &[("listen", ":80")],
        &www,
    )
    .err()
    .unwrap();
    assert!(e.contains("listen"), "{e}");
    // cache_dir inside... the root's parent: refused by the core.
    let e = site_with(
        dir.path(),
        &[("cache_dir", dir.path().display().to_string())],
        &[],
        &www,
    )
    .err()
    .unwrap();
    assert!(e.contains("cache_dir"), "{e}");
}

#[test]
fn headers_short_and_long_cache_vary_debug() {
    let dir = tempfile::tempdir().unwrap();
    let (s, orig) = fixture(
        dir.path(),
        &[("short_cache", "5s"), ("long_cache", "1d"), ("debug_header", "on")],
    );
    let f = file_bytes(&orig);
    let d = decide_all(s.0, Some(&f), Some("image/webp"));
    assert_eq!(
        d,
        D {
            action: INX_ORIGINAL,
            convert: 1,
            vary: 1,
            content_type: None,
            cache_control: Some("public, max-age=5".into()),
            debug: Some("original; reason=not-converted-yet; converting".into()),
            note: "original-converting".into(),
        }
    );
    variant(dir.path(), &orig, "webp", 10);
    let d = decide_all(s.0, Some(&f), Some("image/avif,image/webp,*/*;q=0.8"));
    assert_eq!(
        d,
        D {
            action: INX_VARIANT,
            convert: 0,
            vary: 1,
            content_type: Some("image/webp".into()),
            cache_control: Some("public, max-age=86400".into()),
            debug: Some("variant=webp".into()),
            note: "variant-webp".into(),
        }
    );
    // A client that takes no WebP keeps the original: long cache, still Vary.
    let d = decide_all(s.0, Some(&f), Some("*/*"));
    assert_eq!(
        (
            d.action,
            d.convert,
            d.vary,
            d.cache_control.as_deref(),
            d.debug.as_deref(),
            d.note.as_str()
        ),
        (
            INX_ORIGINAL,
            0,
            1,
            Some("public, max-age=86400"),
            Some("original; reason=not-accepted"),
            "original"
        )
    );
    let d = decide_all(s.0, Some(&f), None);
    assert_eq!(
        (d.action, d.note.as_str()),
        (INX_ORIGINAL, "original"),
        "no Accept header"
    );

    // No caching settings: no Cache-Control at all (the default).
    let dir2 = tempfile::tempdir().unwrap();
    let (s2, orig2) = fixture(dir2.path(), &[]);
    let d = decide_all(s2.0, Some(&file_bytes(&orig2)), Some("image/webp"));
    assert_eq!((d.cache_control, d.debug), (None, None));
}

#[test]
fn smallest_with_one_format_sends_it_and_converts() {
    let dir = tempfile::tempdir().unwrap();
    let (s, orig) = fixture(
        dir.path(),
        &[("policy", "smallest"), ("short_cache", "5s"), ("long_cache", "1d")],
    );
    variant(dir.path(), &orig, "webp", 10);
    let d = decide_all(s.0, Some(&file_bytes(&orig)), Some("image/avif,image/webp"));
    assert_eq!(
        (d.action, d.convert, d.cache_control.as_deref(), d.note.as_str()),
        (INX_VARIANT, 1, Some("public, max-age=5"), "variant-webp")
    );
    variant(dir.path(), &orig, "avif", 5);
    let d = decide_all(s.0, Some(&file_bytes(&orig)), Some("image/avif,image/webp"));
    assert_eq!((d.action, d.convert, d.note.as_str()), (INX_VARIANT, 0, "variant-avif"));
}

#[test]
fn requests_that_are_not_ours_pass_or_fail_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let (s, orig) = fixture(dir.path(), &[("exclude", "private/**")]);
    let root = orig.parent().unwrap().parent().unwrap().to_path_buf();
    let f = |p: &Path| decide_all(s.0, Some(&file_bytes(p)), Some("image/webp"));
    assert_eq!(
        f(Path::new("/elsewhere/a.jpg")).action,
        INX_PASS,
        "another root (an Alias)"
    );
    assert_eq!(f(&root.join("img/missing.jpg")).action, INX_NOT_FOUND);
    assert_eq!(f(&root.join("img/../img/a.jpg")).action, INX_BAD_PATH, "traversal");
    fs::create_dir_all(root.join("private")).unwrap();
    fs::write(root.join("private/a.jpg"), b"x").unwrap();
    assert_eq!(f(&root.join("private/a.jpg")).action, INX_PASS, "excluded");
    fs::write(root.join("img/.hidden.jpg"), b"x").unwrap();
    assert_eq!(f(&root.join("img/.hidden.jpg")).action, INX_PASS, "dot file");
    fs::write(root.join("img/a.txt"), b"x").unwrap();
    assert_eq!(f(&root.join("img/a.txt")).action, INX_PASS, "not an image");
    fs::create_dir_all(root.join("img/dir.jpg")).unwrap();
    assert_ne!(f(&root.join("img/dir.jpg")).action, INX_VARIANT, "a directory");
}

#[test]
fn verify_fd_turns_a_missing_variant_into_original_convert() {
    let dir = tempfile::tempdir().unwrap();
    let (s, orig) = fixture(
        dir.path(),
        &[("short_cache", "5s"), ("long_cache", "1d"), ("debug_header", "on")],
    );
    variant(dir.path(), &orig, "webp", 10);
    let f = c(&orig.display().to_string());
    unsafe {
        let d = inx_decide(s.0, f.as_ptr(), c("image/webp").as_ptr());
        assert_eq!((*d).action, INX_VARIANT);
        // The module could not open it (fd -1).
        assert_eq!(inx_decision_verify_fd(d, -1), 0);
        assert_eq!(((*d).action, (*d).convert, (*d).vary), (INX_ORIGINAL, 1, 1));
        assert!((*d).variant_path.is_null() && (*d).content_type.is_null());
        assert_eq!(
            CStr::from_ptr((*d).cache_control).to_str().unwrap(),
            "public, max-age=5"
        );
        assert_eq!(
            CStr::from_ptr((*d).debug_header).to_str().unwrap(),
            "original; reason=stale-variant; converting"
        );
        inx_decision_free(d);
        // An original decision has nothing to verify.
        let d = inx_decide(s.0, f.as_ptr(), c("*/*").as_ptr());
        assert_eq!(inx_decision_verify_fd(d, 0), 0);
        assert_eq!((*d).action, INX_ORIGINAL);
        inx_decision_free(d);
        // A current variant opened: 1, unchanged.
        let d = inx_decide(s.0, f.as_ptr(), c("image/webp").as_ptr());
        let file = fs::File::open(dir.path().join("cache/img/a.jpg.webp")).unwrap();
        use std::os::fd::AsRawFd;
        assert_eq!(inx_decision_verify_fd(d, file.as_raw_fd()), 1);
        assert_eq!((*d).action, INX_VARIANT);
        inx_decision_free(d);
    }
}

#[test]
fn busy_slots_and_low_disk_start_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (s, orig) = fixture(dir.path(), &[("debug_header", "on")]);
    let cfg = unsafe { (*s.0).cfg.clone() };
    let perms = imagenext_core::perms::Perms::state(&cfg).unwrap();
    let other = RelPath::parse("img/b.jpg").unwrap();
    let held = slots::acquire(&cfg.state_dir, 1, &other, &perms, SystemTime::now()).unwrap();
    let d = decide_all(s.0, Some(&file_bytes(&orig)), Some("image/webp"));
    assert_eq!(
        (d.action, d.convert, d.debug.as_deref()),
        (INX_ORIGINAL, 0, Some("original; reason=busy"))
    );
    drop(held);
    let mine = RelPath::parse("img/a.jpg").unwrap();
    let held = slots::acquire(&cfg.state_dir, 1, &mine, &perms, SystemTime::now()).unwrap();
    let d = decide_all(s.0, Some(&file_bytes(&orig)), Some("image/webp"));
    assert_eq!(d.debug.as_deref(), Some("original; reason=converting"));
    drop(held);
    let d = decide_all(s.0, Some(&file_bytes(&orig)), Some("image/webp"));
    assert_eq!(d.convert, 1, "released");

    let dir = tempfile::tempdir().unwrap();
    let (s, orig) = fixture(dir.path(), &[("debug_header", "on"), ("min_free", "1048576GB")]);
    let d = decide_all(s.0, Some(&file_bytes(&orig)), Some("image/webp"));
    assert_eq!(
        (d.action, d.convert, d.debug.as_deref()),
        (INX_ORIGINAL, 0, Some("original; reason=disk-low"))
    );
}

#[test]
fn busy_slots_still_start_the_converter_after_a_deploy_rewrote_the_original() {
    let dir = tempfile::tempdir().unwrap();
    // Re-stamping needs the records (the fixture turns them off).
    let (s, orig) = fixture(dir.path(), &[("debug_header", "on"), ("records", "auto")]);
    variant(dir.path(), &orig, "webp", 10);
    // The deploy: the same file, another time.
    let later = fs::metadata(&orig).unwrap().modified().unwrap() + std::time::Duration::from_secs(3600);
    fs::File::options()
        .write(true)
        .open(&orig)
        .unwrap()
        .set_modified(later)
        .unwrap();
    let cfg = unsafe { (*s.0).cfg.clone() };
    let perms = imagenext_core::perms::Perms::state(&cfg).unwrap();
    let other = RelPath::parse("img/b.jpg").unwrap();
    let held = slots::acquire(&cfg.state_dir, 1, &other, &perms, SystemTime::now()).unwrap();
    let d = decide_all(s.0, Some(&file_bytes(&orig)), Some("image/webp"));
    assert_eq!((d.action, d.convert), (INX_ORIGINAL, 1), "{:?}", d.debug);
    // A converter re-stamping the site: no more.
    let restamp = imagenext_core::lock::try_lock(
        &slots::restamp_lock_path(&cfg.state_dir),
        None,
        &perms,
        SystemTime::now(),
    )
    .unwrap();
    let d = decide_all(s.0, Some(&file_bytes(&orig)), Some("image/webp"));
    assert_eq!(
        (d.action, d.convert, d.debug.as_deref()),
        (INX_ORIGINAL, 0, Some("original; reason=busy"))
    );
    drop(restamp);
    drop(held);
}

#[test]
fn prepare_marks_a_foreign_state_directory_unusable() {
    let dir = tempfile::tempdir().unwrap();
    let (s, orig) = fixture(dir.path(), &[]);
    let mut err = std::ptr::null_mut();
    assert_eq!(unsafe { inx_site_prepare(s.0, std::ptr::null(), &mut err) }, 0);
    assert!(dir.path().join("state/effective.toml").is_file());
    assert_eq!(unsafe { inx_site_stale(s.0) }, 0);
    assert_eq!(
        decide_all(s.0, Some(&file_bytes(&orig)), Some("image/webp")).action,
        INX_ORIGINAL
    );

    // Another package recorded another cache directory in this state directory.
    let mut other = unsafe { (*s.0).cfg.clone() };
    other.cache_dir = dir.path().join("elsewhere");
    settings::write(&other).unwrap();
    let (s2, _) = fixture(dir.path(), &[]);
    assert_eq!(
        unsafe { inx_site_prepare(s2.0, std::ptr::null(), &mut err) },
        0,
        "logged, not an error"
    );
    assert_eq!(
        decide_all(s2.0, Some(&file_bytes(&orig)), Some("image/webp")).action,
        INX_PASS
    );
    // ... and the sites derived from it inherit that.
    let kv = [c("policy"), c("avif")];
    let p: Vec<*const c_char> = kv.iter().map(|x| x.as_ptr()).collect();
    let d = unsafe { inx_site_derive(s2.0, p.as_ptr(), 1, &mut err) };
    assert_eq!(
        decide_all(d, Some(&file_bytes(&orig)), Some("image/avif")).action,
        INX_PASS
    );
}

#[test]
fn stale_settings_are_reported_to_the_master() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = fixture(dir.path(), &[("webp.quality", "50")]);
    settings::write(unsafe { &(*s.0).cfg }).unwrap();
    assert_eq!(unsafe { inx_site_stale(s.0) }, 0);
    let (s2, orig) = fixture(dir.path(), &[("webp.quality", "90")]);
    assert_eq!(unsafe { inx_site_stale(s2.0) }, 1);
    // Requests keep sending what exists and start the converter (which resets first).
    variant(dir.path(), &orig, "webp", 10);
    let d = decide_all(s2.0, Some(&file_bytes(&orig)), Some("image/webp"));
    assert_eq!((d.action, d.convert), (INX_VARIANT, 1));
}

#[test]
fn before_spawn_writes_effective_toml_or_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = fixture(dir.path(), &[]);
    assert_eq!(unsafe { inx_site_before_spawn(s.0) }, 1);
    let eff = dir.path().join("state/effective.toml");
    let text = fs::read_to_string(&eff).unwrap();
    assert!(text.contains("form = \"apache\""), "{text}");
    // A derived (.htaccess) site rewrites it with its own settings.
    let kv = [c("policy"), c("avif")];
    let p: Vec<*const c_char> = kv.iter().map(|x| x.as_ptr()).collect();
    let mut err = std::ptr::null_mut();
    let d = unsafe { inx_site_derive(s.0, p.as_ptr(), 1, &mut err) };
    assert_eq!(unsafe { inx_site_before_spawn(d) }, 1);
    assert!(fs::read_to_string(&eff).unwrap().contains("policy = \"avif\""));

    #[cfg(unix)]
    if !imagenext_core::perms::is_root() {
        use std::os::unix::fs::PermissionsExt;
        // Cannot write, but an older file exists: the converter may still start.
        let state = dir.path().join("state");
        fs::set_permissions(&state, fs::Permissions::from_mode(0o500)).unwrap();
        assert_eq!(unsafe { inx_site_before_spawn(s.0) }, 1);
        // No file and no way to write one: do not start it.
        let dir2 = tempfile::tempdir().unwrap();
        let (s2, _) = fixture(dir2.path(), &[]);
        fs::create_dir_all(dir2.path().join("state")).unwrap();
        fs::set_permissions(dir2.path().join("state"), fs::Permissions::from_mode(0o500)).unwrap();
        assert_eq!(unsafe { inx_site_before_spawn(s2.0) }, 0);
        fs::set_permissions(dir2.path().join("state"), fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    }
}

static LINES: Mutex<Vec<(c_int, String)>> = Mutex::new(Vec::new());

unsafe extern "C" fn capture(_ctx: *mut c_void, level: c_int, line: *const c_char) {
    LINES
        .lock()
        .unwrap()
        .push((level, CStr::from_ptr(line).to_string_lossy().into_owned()));
}

#[test]
fn log_lines_go_to_the_callback_with_levels() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("root")).unwrap();
    let pk = [
        c("cache_dir"),
        c(&dir.path().join("cache").display().to_string()),
        c("state_dir"),
        c(&dir.path().join("state").display().to_string()),
    ];
    let pp: Vec<*const c_char> = pk.iter().map(|s| s.as_ptr()).collect();
    let root = c(&dir.path().join("root").display().to_string());
    let mut err = std::ptr::null_mut();
    let s = Site(unsafe {
        inx_site_new(
            pp.as_ptr(),
            2,
            std::ptr::null(),
            0,
            root.as_ptr(),
            std::ptr::null(),
            Some(capture),
            std::ptr::null_mut(),
            &mut err,
        )
    });
    assert!(!s.0.is_null());
    unsafe { inx_site_log_spawn_failed(s.0, c("/usr/libexec/x: No such file").as_ptr()) };
    unsafe { inx_site_flush_log(s.0) };
    let lines = LINES.lock().unwrap();
    let l = lines
        .iter()
        .find(|(_, l)| l.contains("convert.spawn_failed"))
        .expect("logged");
    assert_eq!(l.0, 0, "error level");
    assert!(l.1.contains("No such file"));
}

#[test]
fn decisions_from_many_threads() {
    let dir = tempfile::tempdir().unwrap();
    let (s, orig) = fixture(dir.path(), &[]);
    variant(dir.path(), &orig, "webp", 10);
    struct P(*mut inx_site);
    unsafe impl Send for P {}
    unsafe impl Sync for P {}
    let p = Arc::new(P(s.0));
    let f = file_bytes(&orig);
    let handles: Vec<_> = (0..8)
        .map(|i| {
            let p = p.clone();
            let f = f.clone();
            std::thread::spawn(move || {
                let kv = [c("policy"), c(if i % 2 == 0 { "webp" } else { "smallest" })];
                let ptrs: Vec<*const c_char> = kv.iter().map(|x| x.as_ptr()).collect();
                let mut err = std::ptr::null_mut();
                let derived = unsafe { inx_site_derive(p.0, ptrs.as_ptr(), 1, &mut err) } as usize;
                for _ in 0..200 {
                    let d = decide_all(p.0, Some(&f), Some("image/webp"));
                    assert_eq!(d.action, INX_VARIANT);
                    let d = decide_all(p.0, Some(&f), Some("*/*"));
                    assert_eq!(d.action, INX_ORIGINAL);
                }
                (i % 2, derived)
            })
        })
        .collect();
    let mut by_kind: HashMap<usize, usize> = HashMap::new();
    for h in handles {
        let (k, d) = h.join().unwrap();
        assert_ne!(d, 0);
        assert_eq!(
            *by_kind.entry(k).or_insert(d),
            d,
            "one derived site per distinct settings"
        );
    }
    drop(p);
}

#[test]
fn derive_errors_are_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = fixture(dir.path(), &[]);
    let kv = [c("jobs"), c("0")];
    let p: Vec<*const c_char> = kv.iter().map(|x| x.as_ptr()).collect();
    for _ in 0..2 {
        let mut err = std::ptr::null_mut();
        assert!(unsafe { inx_site_derive(s.0, p.as_ptr(), 1, &mut err) }.is_null());
        assert!(unsafe { CStr::from_ptr(err) }.to_string_lossy().contains("jobs"));
        unsafe { inx_string_free(err) };
    }
}

#[test]
fn version_names_the_layout() {
    let v = unsafe { CStr::from_ptr(inx_version()) }.to_str().unwrap();
    assert!(v.contains(&format!("cache layout {}", settings::LAYOUT_VERSION)), "{v}");
    assert_eq!(inx_version(), inx_version());
}

// ---------------------------------------------------------------------------
// The decisions mod_imagenext.c passes to us instead of making them in C

fn handles(s: *const inx_site, f: &str) -> bool {
    let f = c(f);
    unsafe { inx_site_handles(s, f.as_ptr()) == 1 }
}

#[test]
fn extensions_are_matched_on_the_last_segment() {
    let null = std::ptr::null();
    for (f, want) in [
        ("/var/www/a.jpg", true),
        ("/var/www/a.JPG", true),
        ("/var/www/a.b.Jpeg", true),
        ("a.gif", true),
        ("/x/.png", true), // the core refuses dot files later
        ("/var/www/a.webp", false),
        ("/var/www/a.jp", false), // a prefix of jpg
        ("/var/www/a.pg", false), // a suffix of jpg
        ("/var/www/a.jpg jpeg", false),
        ("/var/www/a.", false),
        ("/var/www/jpg", false),
        ("/var/w.jpg/a", false), // a dot in a directory
        ("/var/www/a.abcdefghijklmnop", false),
    ] {
        assert_eq!(handles(null, f), want, "{f}");
    }
    unsafe { assert_eq!(inx_site_handles(null, std::ptr::null()), 0) };
    // Not UTF-8: the extension is still compared.
    let raw = CString::new(b"/var/www/\xff.jpg".to_vec()).unwrap();
    unsafe { assert_eq!(inx_site_handles(null, raw.as_ptr()), 1) };

    let dir = tempfile::tempdir().unwrap();
    let (s, _) = fixture(dir.path(), &[("extensions", "png JFIF")]);
    assert!(handles(s.0, "/a.PNG"));
    assert!(handles(s.0, "/a.jfif"));
    assert!(!handles(s.0, "/a.jpg"));
}

#[test]
fn settings_in_directories_only_at_the_document_root() {
    let ok = |d: Option<&str>, p: Option<&str>| {
        let (d, p) = (d.map(c), p.map(c));
        unsafe {
            inx_settings_allowed_in(
                d.as_ref().map_or(std::ptr::null(), |x| x.as_ptr()),
                p.as_ref().map_or(std::ptr::null(), |x| x.as_ptr()),
            ) == 1
        }
    };
    assert!(ok(Some("/var/www/html"), Some("/var/www/html/")));
    assert!(ok(Some("/var/www//"), Some("/var/www")));
    assert!(ok(Some("/"), Some("//")));
    assert!(!ok(Some("/var/www/html"), Some("/var/www/html/img/")));
    assert!(!ok(Some("/var/www"), Some("/var/ww")));
    assert!(!ok(Some("/var/www"), Some("/var/wwwx")));
    assert!(ok(Some("/var/www/html"), None), "server configuration or virtual host");
    assert!(ok(None, Some("/srv")), "no document root known");
}

#[test]
fn on_off_merges_and_log_levels_map() {
    // server -> virtual host -> <Directory> -> .htaccess
    assert_eq!(inx_merge_enabled(-1, -1), -1);
    assert_eq!(inx_merge_enabled(1, -1), 1);
    assert_eq!(inx_merge_enabled(1, 0), 0);
    assert_eq!(inx_merge_enabled(0, 1), 1);
    assert_eq!(inx_merge_enabled(inx_merge_enabled(1, -1), 0), 0);
    for (l, want) in [(0, 3), (1, 4), (2, 6), (3, 7), (-5, 3), (9, 7)] {
        assert_eq!(inx_log_level(l, 3, 4, 6, 7), want, "{l}");
    }
}

#[test]
fn only_static_get_and_head_of_images_are_eligible() {
    let file = c("/var/www/html/img/a.jpg");
    let base = || inx_request {
        enabled: 1,
        subrequest: 0,
        method_get: 1,
        proxyreq: 0,
        handler: std::ptr::null(),
        regular_file: 1,
        path_info: std::ptr::null(),
        filename: file.as_ptr(),
    };
    let null = std::ptr::null();
    let el = |r: &inx_request, s: *const inx_site| unsafe { inx_request_eligible(r, s) == 1 };
    assert!(el(&base(), null));
    let dh = c("default-handler");
    assert!(el(
        &inx_request {
            handler: dh.as_ptr(),
            ..base()
        },
        null
    ));
    let fcgi = c("proxy:fcgi://127.0.0.1:9000");
    let php = c("application/x-httpd-php");
    let extra = c("/extra");
    let empty = c("");
    let script = c("/var/www/html/a.php");
    let refused = [
        inx_request { enabled: -1, ..base() },
        inx_request { enabled: 0, ..base() },
        inx_request {
            subrequest: 1,
            ..base()
        },
        inx_request {
            method_get: 0,
            ..base()
        }, // POST, PUT, OPTIONS ...
        inx_request { proxyreq: 1, ..base() },
        inx_request {
            handler: fcgi.as_ptr(),
            ..base()
        },
        inx_request {
            handler: php.as_ptr(),
            ..base()
        },
        inx_request {
            regular_file: 0,
            ..base()
        }, // missing, a directory
        inx_request {
            path_info: extra.as_ptr(),
            ..base()
        },
        inx_request {
            filename: std::ptr::null(),
            ..base()
        },
        inx_request {
            filename: script.as_ptr(),
            ..base()
        },
    ];
    for (i, r) in refused.iter().enumerate() {
        assert!(!el(r, null), "row {i}");
    }
    assert!(el(
        &inx_request {
            path_info: empty.as_ptr(),
            ..base()
        },
        null
    ));
    unsafe { assert_eq!(inx_request_eligible(std::ptr::null(), null), 0) };

    // A site's own extensions replace the defaults.
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = fixture(dir.path(), &[("extensions", "png")]);
    assert!(!el(&base(), s.0));
}

#[test]
fn directives_are_found_by_key() {
    unsafe {
        let d = inx_directive_find(c("webp.quality").as_ptr());
        assert!(!d.is_null());
        assert_eq!(CStr::from_ptr((*d).name).to_str().unwrap(), "ImageNextWebpQuality");
        assert!(inx_directive_find(c("nope").as_ptr()).is_null());
        assert!(inx_directive_find(std::ptr::null()).is_null());
    }
}

/// The headers the module copies into `headers_out`, in order.
fn headers(d: *const inx_decision) -> Vec<(String, String, c_int)> {
    let mut out = Vec::new();
    let (mut n, mut v, mut m) = (std::ptr::null(), std::ptr::null(), 0);
    unsafe {
        let mut i = 0;
        while inx_decision_header(d, i, &mut n, &mut v, &mut m) == 1 {
            out.push((opt(n).unwrap(), opt(v).unwrap(), m));
            i += 1;
        }
    }
    out
}

#[test]
fn response_headers_are_listed_for_the_module() {
    let dir = tempfile::tempdir().unwrap();
    let (s, orig) = fixture(
        dir.path(),
        &[("short_cache", "5s"), ("long_cache", "1d"), ("debug_header", "on")],
    );
    let f = c(&orig.display().to_string());
    let h = |pairs: &[(&str, &str, c_int)]| -> Vec<(String, String, c_int)> {
        pairs
            .iter()
            .map(|(a, b, m)| (a.to_string(), b.to_string(), *m))
            .collect()
    };
    unsafe {
        let d = inx_decide(s.0, f.as_ptr(), c("image/webp").as_ptr());
        assert_eq!(
            headers(d),
            h(&[
                ("Vary", "Accept", 1),
                ("Cache-Control", "public, max-age=5", 0),
                ("X-Imagenext", "original; reason=not-converted-yet; converting", 0)
            ])
        );
        inx_decision_free(d);

        let v = variant(dir.path(), &orig, "webp", 10);
        let d = inx_decide(s.0, f.as_ptr(), c("image/webp").as_ptr());
        assert_eq!(
            headers(d),
            h(&[
                ("Vary", "Accept", 1),
                ("Cache-Control", "public, max-age=86400", 0),
                ("X-Imagenext", "variant=webp", 0)
            ])
        );
        // The variant is gone when opened: the headers now describe the original.
        fs::remove_file(&v).unwrap();
        assert_eq!(inx_decision_verify_fd(d, -1), 0);
        assert_eq!(
            headers(d),
            h(&[
                ("Vary", "Accept", 1),
                ("Cache-Control", "public, max-age=5", 0),
                ("X-Imagenext", "original; reason=stale-variant; converting", 0)
            ])
        );
        inx_decision_free(d);

        // Not ours (outside the root): only the debug header, never Vary or Cache-Control.
        let d = inx_decide(s.0, c("/elsewhere/a.jpg").as_ptr(), c("image/webp").as_ptr());
        assert_eq!(headers(d), h(&[("X-Imagenext", "pass", 0)]));
        inx_decision_free(d);

        // Defaults: Vary only.
        let dir2 = tempfile::tempdir().unwrap();
        let (s2, orig2) = fixture(dir2.path(), &[]);
        let f2 = c(&orig2.display().to_string());
        let d = inx_decide(s2.0, f2.as_ptr(), c("image/webp").as_ptr());
        assert_eq!(headers(d), h(&[("Vary", "Accept", 1)]));
        // NULL outputs and decisions are refused, not written.
        let mut n = std::ptr::null();
        assert_eq!(
            inx_decision_header(d, 0, &mut n, std::ptr::null_mut(), std::ptr::null_mut()),
            0
        );
        assert_eq!(
            inx_decision_header(std::ptr::null(), 0, &mut n, &mut n, std::ptr::null_mut()),
            0
        );
        inx_decision_free(d);
    }
}
