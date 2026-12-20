//! The shared pieces of imagenext-batch and imagenext-watch on temporary
//! directories: loading the settings (per OS defaults, `--root`), the
//! last-run file, `check`'s items, `status`'s count of unconverted originals,
//! `reset` through the plan / check / act flow, and the permission checks
//! with made-up accounts.

use std::path::{Path, PathBuf};
use std::time::Duration;

use imagenext_cli::check::{self, Level};
use imagenext_cli::load::{self, Failure, RootArgs};
use imagenext_cli::{lastrun, reset, status, system, Out, Program};
use imagenext_core::config::Found;
use imagenext_core::platform::Os;
use imagenext_core::{exit, Config, Form, Logger, Platform};
use imagenext_worker::Summary;

const QUIET_JSON: Out = Out {
    json: true,
    quiet: true,
};

struct Site {
    dir: tempfile::TempDir,
    root: PathBuf,
}

/// `<tmp>/html/img/a.jpg` (not a real image: nothing here converts).
fn site() -> Site {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("html");
    std::fs::create_dir_all(root.join("img")).unwrap();
    std::fs::write(root.join("img/a.jpg"), b"jpeg").unwrap();
    std::fs::write(root.join("img/b.png"), b"png").unwrap();
    std::fs::write(root.join("index.html"), b"<html>").unwrap();
    Site { dir, root }
}

impl Site {
    fn toml(&self, name: &str, extra: &str) -> PathBuf {
        let p = self.dir.path().join(name);
        std::fs::write(
            &p,
            format!(
                "root = \"{}\"\nstate_dir = \"{}\"\nmin_free = \"0\"\nrecords_map_size_mb = 16\n{extra}",
                self.root.display(),
                self.dir.path().join("state").display()
            ),
        )
        .unwrap();
        p
    }

    fn platform(&self, os: Os) -> Platform {
        let mut p = Platform::for_os(os);
        p.config_dir = self.dir.path().join("etc");
        p.site_base = self.dir.path().join("lib");
        p
    }
}

fn err(r: Result<load::Loaded, Failure>) -> Failure {
    match r {
        Ok(l) => panic!("loaded {:?}", l.path),
        Err(f) => f,
    }
}

#[test]
fn batch_loads_a_file_given_with_config() {
    let s = site();
    let p = s.toml("batch.toml", "policy = \"smallest\"\n");
    let l = load::batch(Some(&p), None, &Platform::current()).unwrap();
    assert_eq!(l.found, Some(Found::Option));
    assert_eq!(l.path.as_deref(), Some(p.as_path()));
    assert_eq!(l.args(), vec!["--config".to_string(), p.display().to_string()]);
    assert_eq!(l.describe(), p.display().to_string());
    assert_eq!(l.config.form, Form::Batch);
}

#[test]
fn a_missing_file_says_where_it_looked_and_how_it_was_found() {
    let s = site();
    let missing = s.dir.path().join("nope.toml");
    let f = err(load::batch(Some(&missing), None, &Platform::current()));
    assert_eq!(f.code, exit::CONFIG);
    assert!(f.message.contains("given with --config"), "{}", f.message);
    assert!(f.message.contains("--root <dir>"), "{}", f.message);

    // The default of each OS (IMAGENEXT_CONFIG unset in the test environment).
    if std::env::var_os("IMAGENEXT_CONFIG").is_none() {
        let f = err(load::batch(None, None, &s.platform(Os::Linux)));
        assert!(f.message.contains("batch.toml (the default)"), "{}", f.message);
        let f = err(load::watch(None, &s.platform(Os::Linux)));
        assert!(
            f.message.contains("watch.toml") && !f.message.contains(".sample"),
            "{}",
            f.message
        );
        // FreeBSD packages ship watch.toml.sample.
        let f = err(load::watch(None, &s.platform(Os::FreeBsd)));
        assert!(f.message.contains("watch.toml.sample to start"), "{}", f.message);
    }
}

#[test]
fn the_default_file_is_in_the_platforms_config_dir() {
    if std::env::var_os("IMAGENEXT_CONFIG").is_some() {
        return;
    }
    let s = site();
    let etc = s.dir.path().join("etc");
    std::fs::create_dir_all(&etc).unwrap();
    let src = s.toml("w.toml", "");
    std::fs::copy(&src, etc.join("watch.toml")).unwrap();
    let l = load::watch(None, &s.platform(Os::Linux)).unwrap();
    assert_eq!(l.found, Some(Found::Default));
    assert_eq!(l.path, Some(etc.join("watch.toml")));
    assert_eq!(l.config.form, Form::Watch);
}

#[test]
fn per_os_platform_defaults() {
    let p = Platform::for_os(Os::Linux);
    assert_eq!(p.config_dir, Path::new("/etc/imagenext"));
    assert_eq!(p.site_base, Path::new("/var/lib/imagenext"));
    let p = Platform::for_os(Os::FreeBsd);
    assert_eq!(p.config_dir, Path::new("/usr/local/etc/imagenext"));
    assert_eq!(p.site_base, Path::new("/var/db/imagenext"));
    let p = Platform::for_os(Os::Windows);
    assert_eq!(p.config_dir, Path::new(r"C:\ProgramData\imagenext"));
    // The web server's user per OS.
    assert_eq!(load::default_web_user(&Platform::for_os(Os::FreeBsd)), "www");
    assert_eq!(load::default_web_user(&Platform::for_os(Os::Windows)), "LocalService");
    let linux = load::default_web_user(&Platform::for_os(Os::Linux));
    assert!(linux == "www-data" || linux == "apache", "{linux}");
}

#[test]
fn root_options() {
    let s = site();
    let cache = s.dir.path().join("cache");
    let state = s.dir.path().join("st");
    let args = RootArgs {
        root: s.root.clone(),
        cache: Some(cache.clone()),
        state: Some(state.clone()),
    };
    let l = load::batch(None, Some(args.clone()), &Platform::current()).unwrap();
    assert!(l.path.is_none() && l.found.is_none());
    assert_eq!(l.config.cache_dir, cache);
    assert_eq!(l.config.state_dir, state);
    assert_eq!(
        l.args(),
        vec![
            "--root".to_string(),
            s.root.display().to_string(),
            "--cache".into(),
            cache.display().to_string(),
            "--state".into(),
            state.display().to_string()
        ]
    );
    assert_eq!(l.describe(), l.args().join(" "));
    // Not both.
    let p = s.toml("batch.toml", "");
    let f = err(load::batch(Some(&p), Some(args), &Platform::current()));
    assert_eq!(f.code, exit::CONFIG);
    assert!(f.message.contains("cannot be used together"));
    // --root alone: the cache inside the root.
    let l = load::batch(
        None,
        Some(RootArgs {
            root: s.root.clone(),
            ..Default::default()
        }),
        &Platform::current(),
    )
    .unwrap();
    assert_eq!(l.config.cache_dir, s.root.join("imagenext"));
}

#[test]
fn a_bad_file_is_a_configuration_error_naming_the_file() {
    let s = site();
    let p = s.toml("batch.toml", "no_such_key = 1\n");
    let f = err(load::batch(Some(&p), None, &Platform::current()));
    assert_eq!(f.code, exit::CONFIG);
    assert!(f.message.starts_with(&p.display().to_string()), "{}", f.message);
    // Watch reads only its own file's keys.
    let p = s.toml("watch.toml", "inventory = \"nonsense\"\n");
    let f = err(load::watch(Some(&p), &Platform::current()));
    assert_eq!(f.code, exit::CONFIG, "{}", f.message);
}

#[test]
fn quote_only_what_needs_it() {
    assert_eq!(load::quote("/var/www/html"), "/var/www/html");
    assert_eq!(load::quote("C:\\sites\\a"), "C:\\sites\\a");
    assert_eq!(load::quote("/var/www/my site"), "\"/var/www/my site\"");
    assert_eq!(load::quote("a\"b"), "\"a\\\"b\"");
    assert_eq!(load::quote(""), "\"\"");
}

#[test]
fn last_run_round_trips() {
    let s = site();
    let p = s.toml("batch.toml", "");
    let l = load::batch(Some(&p), None, &Platform::current()).unwrap();
    assert!(lastrun::read(&l.config).is_none());
    std::fs::create_dir_all(&l.config.state_dir).unwrap();
    let sum = Summary {
        converted: 3,
        fresh: 2,
        adopted: 4,
        incomplete: true,
        errors: vec!["x".into(), "y".into()],
        ..Default::default()
    };
    lastrun::write(&l.config, "imagenext-batch", "run", &sum, Duration::from_millis(1500));
    let v = lastrun::read(&l.config).unwrap();
    assert_eq!(v["program"], "imagenext-batch");
    assert_eq!(v["trigger"], "run");
    assert_eq!(v["converted"], 3);
    assert_eq!(v["incomplete"], true);
    assert_eq!(v["errors"], 2, "a count, not the messages");
    assert_eq!(v["ms"], 1500);
    assert!(v["finished"].as_str().unwrap().contains('T'));
    // A broken file reads as none.
    std::fs::write(l.config.state_dir.join(lastrun::FILE_NAME), "{").unwrap();
    assert!(lastrun::read(&l.config).is_none());
}

fn config(s: &Site, extra: &str) -> Config {
    let p = s.toml("batch.toml", extra);
    load::batch(Some(&p), None, &Platform::current()).unwrap().config
}

#[test]
fn status_counts_unconverted_originals_from_the_files() {
    let s = site();
    let c = config(&s, "policy = \"webp\"\n");
    assert_eq!(status::unconverted(&c), (2, 2), "two images, the page is not one");
    // A variant with the original's time: converted. A mark too.
    let t = std::fs::metadata(s.root.join("img/a.jpg")).unwrap().modified().unwrap();
    std::fs::create_dir_all(c.cache_dir.join("img")).unwrap();
    for name in ["img/a.jpg.webp", "img/b.png.webp.none"] {
        let p = c.cache_dir.join(name);
        std::fs::write(&p, b"").unwrap();
        let src = s.root.join(name.trim_end_matches(".none").trim_end_matches(".webp"));
        let ts = std::fs::metadata(src).unwrap().modified().unwrap();
        std::fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(ts)
            .unwrap();
    }
    assert_eq!(status::unconverted(&c), (2, 0));
    // An older variant (another time) does not count.
    std::fs::File::options()
        .write(true)
        .open(c.cache_dir.join("img/a.jpg.webp"))
        .unwrap()
        .set_modified(t - Duration::from_secs(10))
        .unwrap();
    assert_eq!(status::unconverted(&c), (2, 1));
    // smallest wants both formats.
    let c = config(&s, "policy = \"smallest\"\n");
    assert_eq!(status::unconverted(&c), (2, 2));
    assert_eq!(
        status::run(&QUIET_JSON, Program::Batch, &c),
        exit::OK,
        "status prints, it does not fail"
    );
}

#[test]
fn check_items_for_a_fresh_site() {
    let s = site();
    let p = s.toml("batch.toml", "");
    let mut l = load::batch(Some(&p), None, &Platform::current()).unwrap();
    l.plan_state(&Platform::current());
    let items = check::common(Program::Batch, &l, None);
    let fails: Vec<_> = items.iter().filter(|i| i.level == Level::Fail).collect();
    assert!(fails.is_empty(), "{fails:?}");
    let text: Vec<&str> = items.iter().map(|i| i.text.as_str()).collect();
    assert!(text[0].contains("is valid (policy"), "{text:?}");
    assert!(
        text.iter().any(|t| t.contains("root") && t.contains("readable")),
        "{text:?}"
    );
    assert!(
        text.iter()
            .any(|t| t.starts_with("cache_dir") && t.contains("missing; it can be created")),
        "{text:?}"
    );
    assert!(text.iter().any(|t| t.contains("cache layout none yet")), "{text:?}");
    assert!(text.contains(&"records: none yet"), "{text:?}");
    assert!(text.contains(&"no run holds the lock"), "{text:?}");
    assert_eq!(check::report(&QUIET_JSON, &items), exit::OK);
}

#[test]
fn check_fails_when_the_state_belongs_to_another_cache() {
    let s = site();
    let p = s.toml("batch.toml", "");
    let mut l = load::batch(Some(&p), None, &Platform::current()).unwrap();
    // The state belongs to another cache_dir.
    let mut other = l.config.clone();
    other.cache_dir = s.dir.path().join("other-cache");
    std::fs::create_dir_all(&other.state_dir).unwrap();
    imagenext_core::settings::write(&other).unwrap();
    l.plan_state(&Platform::current());
    let items = check::common(Program::Watch, &l, None);
    let fail = items.iter().find(|i| i.level == Level::Fail).expect("a failure");
    assert!(
        fail.hint.as_deref().unwrap_or("").contains("align cache_dir"),
        "{fail:?}"
    );
    assert_eq!(check::report(&Out::new(false, true), &items), exit::CONFIG);
}

#[test]
fn check_wording_per_system() {
    let u = check::as_user("www", "imagenext-batch check");
    let r = check::as_root("imagenext-batch run");
    if cfg!(target_os = "freebsd") {
        assert_eq!(u, "su -m www -c 'imagenext-batch check'");
        assert_eq!(r, "imagenext-batch run (as root)");
    } else if cfg!(windows) {
        assert_eq!(r, "imagenext-batch run (as Administrator)");
    } else {
        assert_eq!(u, "sudo -u www imagenext-batch check");
        assert_eq!(r, "sudo imagenext-batch run");
    }
}

#[test]
fn reset_dry_run_and_yes() {
    let s = site();
    let c = config(&s, "policy = \"webp\"\n");
    std::fs::create_dir_all(c.cache_dir.join("img")).unwrap();
    std::fs::write(c.cache_dir.join("img/a.jpg.webp"), b"v").unwrap();
    std::fs::write(c.cache_dir.join("img/b.png.webp.none"), b"").unwrap();
    std::fs::write(c.cache_dir.join("img/keep.txt"), b"mine").unwrap();
    std::fs::create_dir_all(&c.state_dir).unwrap();
    imagenext_core::settings::write(&c).unwrap();
    let log = Logger::null();
    let dry = system::Options {
        yes: false,
        dry_run: true,
    };
    assert_eq!(reset::run(&QUIET_JSON, dry, &c, &log), exit::OK);
    assert!(c.cache_dir.join("img/a.jpg.webp").exists(), "a dry run changes nothing");
    // No terminal and no --yes: nothing.
    assert_eq!(
        reset::run(&QUIET_JSON, system::Options::default(), &c, &log),
        exit::NOT_CHANGED
    );
    assert!(c.cache_dir.join("img/a.jpg.webp").exists());
    // A run holds the lock: 3, nothing removed.
    let lock = imagenext_worker::lock_site(&c, &log).unwrap();
    let yes = system::Options {
        yes: true,
        dry_run: false,
    };
    assert_eq!(reset::run(&QUIET_JSON, yes, &c, &log), exit::LOCKED);
    assert!(c.cache_dir.join("img/a.jpg.webp").exists());
    drop(lock);
    assert_eq!(reset::run(&QUIET_JSON, yes, &c, &log), exit::OK);
    assert!(!c.cache_dir.join("img/a.jpg.webp").exists());
    assert!(!c.cache_dir.join("img/b.png.webp.none").exists());
    assert!(c.cache_dir.join("img/keep.txt").exists(), "only variants and marks go");
    assert!(!c.state_dir.join("settings").exists());
    assert!(s.root.join("img/a.jpg").exists(), "never the originals");
}

#[test]
fn reset_refuses_a_state_dir_that_is_not_image_nexts() {
    let s = site();
    let c = config(&s, "");
    std::fs::create_dir_all(&c.state_dir).unwrap();
    std::fs::write(c.state_dir.join("someone-elses.txt"), b"x").unwrap();
    let yes = system::Options {
        yes: true,
        dry_run: false,
    };
    assert_eq!(reset::run(&QUIET_JSON, yes, &c, &Logger::null()), exit::NOT_CHANGED);
    assert!(c.state_dir.join("someone-elses.txt").exists());
}

#[cfg(unix)]
mod access {
    use super::*;
    use imagenext_cli::access::{can, existing, Account, Want};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    fn chmod(p: &Path, m: u32) {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
    }

    /// The owner of `p` as an account, another user in its group, and a stranger.
    fn accounts(p: &Path) -> (Account, Account, Account) {
        let md = std::fs::metadata(p).unwrap();
        let owner = Account {
            name: "owner".into(),
            uid: md.uid(),
            gid: md.gid(),
            groups: vec![md.gid()],
        };
        let member = Account {
            name: "member".into(),
            uid: 999_001,
            gid: 999_001,
            groups: vec![md.gid()],
        };
        let stranger = Account {
            name: "stranger".into(),
            uid: 999_002,
            gid: 999_002,
            groups: vec![],
        };
        (owner, member, stranger)
    }

    #[test]
    fn modes_owner_group_other() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("d");
        std::fs::create_dir(&d).unwrap();
        let f = d.join("f");
        std::fs::write(&f, b"x").unwrap();
        // Ancestors of a temp dir may not be enterable by others (macOS /var/folders):
        // only the owner is checked there.
        let (owner, member, stranger) = accounts(&d);
        chmod(&d, 0o750);
        chmod(&f, 0o640);
        assert!(can(&owner, &f, Want::Write).is_ok());
        assert!(can(&owner, &d, Want::Write).is_ok());
        let open_path = std::env::temp_dir()
            .ancestors()
            .all(|a| std::fs::metadata(a).map(|m| m.mode() & 0o001 != 0).unwrap_or(true));
        if open_path {
            assert!(can(&member, &f, Want::Read).is_ok());
            assert!(can(&member, &f, Want::Write)
                .unwrap_err()
                .contains("member cannot write"));
            assert!(can(&stranger, &f, Want::Read).unwrap_err().contains("cannot enter"));
        }
        // Read needs the path to exist; write may create it under a writable directory.
        let new = d.join("new/sub");
        assert!(can(&owner, &new, Want::Read).unwrap_err().contains("does not exist"));
        assert!(can(&owner, &new, Want::Write).is_ok());
        chmod(&d, 0o550);
        let e = can(&owner, &new, Want::Write).unwrap_err();
        assert!(e.contains("cannot create") && e.contains("is not writable"), "{e}");
        chmod(&d, 0o750);
        // root can do anything.
        let root = Account {
            name: "root".into(),
            uid: 0,
            gid: 0,
            groups: vec![],
        };
        assert!(can(&root, Path::new("/nonexistent/x"), Want::Read).is_ok());
        assert_eq!(existing(&new), d);
    }

    #[test]
    fn the_current_user_exists() {
        let me = Account::current();
        assert!(!me.name.is_empty());
        assert!(me.in_group(me.gid) || me.groups.is_empty());
        let again = Account::lookup(&me.name);
        if let Ok(a) = again {
            assert_eq!(a.uid, me.uid);
        }
        assert!(Account::lookup("no-such-user-imagenext-test").is_err());
        assert_eq!(
            imagenext_cli::access::primary_group("no-such-user-imagenext-test"),
            "no-such-user-imagenext-test"
        );
    }
}
