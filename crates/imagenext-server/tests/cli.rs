//! The commands of the binary: `check` (one line per item, exit codes),
//! `prepare`, `version`, `llm`, the foreground daemon and its stop, and
//! `service` where there is none (macOS).

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_imagenext-server");

fn site() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("html")).unwrap();
    dir
}

fn config(dir: &Path, extra: &str) -> PathBuf {
    let p = dir.join("server.toml");
    std::fs::write(
        &p,
        format!("root = \"html\"\ncache_dir = \"cache\"\nstate_dir = \"state\"\nlisten = \"127.0.0.1:0\"\n{extra}"),
    )
    .unwrap();
    p
}

fn run(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .env_remove("IMAGENEXT_CONFIG")
        .output()
        .unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn check(cfg: &Path) -> (i32, String) {
    let o = run(&["check", "--config", cfg.to_str().unwrap()]);
    (o.status.code().unwrap(), text(&o))
}

#[test]
fn version_llm_and_help() {
    let o = run(&["version"]);
    assert!(o.status.success());
    let t = text(&o);
    assert!(
        t.starts_with(&format!("imagenext-server {}", env!("CARGO_PKG_VERSION"))),
        "{t}"
    );
    assert!(t.contains("cache layout ") && t.contains("libwebp "), "{t}");
    let o = run(&["llm"]);
    assert!(o.status.success());
    assert_eq!(String::from_utf8_lossy(&o.stdout), imagenext_server::LLM_REFERENCE);
    let o = run(&["--help"]);
    assert!(text(&o).contains("Without a command it runs in the foreground"));
    let o = run(&["no-such-command"]);
    assert_eq!(o.status.code(), Some(2));
}

#[test]
fn check_a_good_configuration() {
    let dir = site();
    let cfg = config(dir.path(), "");
    let (code, out) = check(&cfg);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("(--config)"), "{out}");
    assert!(out.contains("  ok    local mode: root "), "{out}");
    assert!(out.contains("can listen on 127.0.0.1:0"), "{out}");
    assert!(out.contains("can read "), "{out}");
    assert!(out.contains("cache_dir ") && out.contains("will be created"), "{out}");
    assert!(out.contains("no cache yet"), "{out}");
    assert!(out.contains("no Cache-Control"), "{out}");
    assert!(out.ends_with("All checks passed.\n"), "{out}");

    // Through the environment.
    let o = Command::new(BIN)
        .arg("check")
        .env("IMAGENEXT_CONFIG", &cfg)
        .output()
        .unwrap();
    assert!(text(&o).contains("(IMAGENEXT_CONFIG)"), "{}", text(&o));
}

#[test]
fn check_warnings_do_not_fail() {
    let dir = site();
    let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = busy.local_addr().unwrap();
    let cfg = config(
        dir.path(),
        "short_cache = \"5s\"\ndebug_header = true\nmin_free = \"100000GB\"\n",
    );
    // `--listen` belongs to the program, before the command.
    let o = run(&[
        "--listen",
        &addr.to_string(),
        "check",
        "--config",
        cfg.to_str().unwrap(),
    ]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(0), "{out}");
    assert!(out.contains(&format!("warn  {addr} is in use")), "{out}");
    assert!(
        out.contains("warn  only one of short_cache / long_cache is set"),
        "{out}"
    );
    assert!(out.contains("warn  debug_header = true"), "{out}");
    assert!(out.contains("is below min_free"), "{out}");
    drop(busy);

    // A UNIX socket in a directory that does not exist yet.
    let cfg = config(dir.path(), "");
    let sock = format!("unix:{}/run/x.sock", dir.path().display());
    let o = run(&["--listen", &sock, "check", "--config", cfg.to_str().unwrap()]);
    assert!(text(&o).contains("does not exist yet"), "{}", text(&o));
    // An existing one.
    let sock = format!("unix:{}/x.sock", dir.path().display());
    let o = run(&["--listen", &sock, "check", "--config", cfg.to_str().unwrap()]);
    assert!(text(&o).contains("  ok    unix socket "), "{}", text(&o));
}

#[test]
fn check_failures_and_exit_codes() {
    let dir = site();
    // Missing and invalid: 2.
    let missing = dir.path().join("nope.toml");
    let (code, out) = check(&missing);
    assert_eq!(code, 2);
    assert!(out.contains("does not exist"), "{out}");
    let bad = dir.path().join("bad.toml");
    std::fs::write(&bad, "no_such_key = 1\n").unwrap();
    let (code, out) = check(&bad);
    assert_eq!(code, 2);
    assert!(out.contains("is invalid"), "{out}");
    let o = run(&[
        "--listen",
        "nonsense",
        "check",
        "--config",
        config(dir.path(), "").to_str().unwrap(),
    ]);
    assert!(text(&o).contains("is invalid"), "{}", text(&o));
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));

    // The state directory belongs to another cache: 1.
    let cfg = config(dir.path(), "");
    std::fs::create_dir_all(dir.path().join("state")).unwrap();
    std::fs::write(
        dir.path().join("state/settings"),
        "layout = 3\nconversion = x\ncache_dir = /elsewhere\n",
    )
    .unwrap();
    let (code, out) = check(&cfg);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("FAIL") && out.contains("set cache_dir to the recorded one"),
        "{out}"
    );

    // An unknown layout: 1.
    std::fs::write(
        dir.path().join("state/settings"),
        format!(
            "layout = 999\nconversion = x\ncache_dir = {}\n",
            dir.path().join("cache").display()
        ),
    )
    .unwrap();
    let (code, out) = check(&cfg);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("imagenext-batch reset"), "{out}");

    // Unreadable root, unwritable cache: 1 (not as root, who reads everything).
    #[cfg(unix)]
    if !imagenext_core::perms::is_root() {
        use std::os::unix::fs::PermissionsExt;
        let dir = site();
        let cfg = config(dir.path(), "");
        std::fs::create_dir_all(dir.path().join("cache")).unwrap();
        std::fs::set_permissions(dir.path().join("html"), std::fs::Permissions::from_mode(0o000)).unwrap();
        std::fs::set_permissions(dir.path().join("cache"), std::fs::Permissions::from_mode(0o555)).unwrap();
        let (code, out) = check(&cfg);
        std::fs::set_permissions(dir.path().join("html"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(dir.path().join("cache"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(code, 1, "{out}");
        assert!(out.contains("FAIL  cannot read root"), "{out}");
        assert!(out.contains("FAIL  cannot write cache_dir"), "{out}");
    }
}

#[test]
fn check_a_stale_cache_and_proxy_mode() {
    let dir = site();
    let cfg = config(dir.path(), "");
    // Build the cache with the defaults: prepare writes nothing but the directories,
    // so open it once through the daemon's start (run with an immediate stop).
    let code = imagenext_server::run::run(
        &cfg,
        Some("127.0.0.1:0"),
        imagenext_core::log::Sink::Null,
        Some(Box::pin(async {})),
    );
    assert_eq!(code, 0);
    let (code, out) = check(&cfg);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("matches cache_dir"), "{out}");
    let cfg = config(dir.path(), "[webp]\nquality = 30\n");
    let (code, out) = check(&cfg);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("warn  the cache was built with other conversion settings"),
        "{out}"
    );

    // Proxy mode with an origin that does not answer: a warning.
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let pdir = tempfile::tempdir().unwrap();
    let p = pdir.path().join("server.toml");
    std::fs::write(
        &p,
        format!(
            "origin = \"http://{closed}\"\nroot = \"originals\"\ncache_dir = \"cache\"\nstate_dir = \"state\"\nlisten = \"127.0.0.1:0\"\norigin_timeout = \"2s\"\n"
        ),
    )
    .unwrap();
    let (code, out) = check(&p);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("  ok    proxy mode: origin http://"), "{out}");
    assert!(out.contains("root ") && out.contains("will be created"), "{out}");
    assert!(
        out.contains(&format!("warn  origin http://{closed} does not answer")),
        "{out}"
    );
}

#[test]
fn prepare_creates_the_directories() {
    let dir = site();
    let cfg = config(dir.path(), "");
    let o = run(&["prepare", "--dry-run", "--config", cfg.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("would create"), "{}", text(&o));
    assert!(!dir.path().join("state").exists());
    let o = run(&["prepare", "--config", cfg.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("created "), "{}", text(&o));
    assert!(dir.path().join("state").is_dir());
    assert!(dir.path().join("cache").is_dir());
    // Quiet once they exist (every start of the service).
    let o = run(&["prepare", "--config", cfg.to_str().unwrap()]);
    assert!(o.status.success());
    assert_eq!(text(&o), "");
    // No settings file: a runtime error (the unit's ExecStartPre fails, the service does not start).
    let o = run(&["prepare", "--config", dir.path().join("nope.toml").to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd", windows)))]
#[test]
fn no_service_on_this_system() {
    let o = run(&["service", "install", "--dry-run"]);
    assert_eq!(o.status.code(), Some(5));
    assert!(text(&o).contains("no service on this system"));
    let o = run(&["service", "uninstall", "--yes"]);
    assert_eq!(o.status.code(), Some(5));
    let o = run(&["--service"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(text(&o).contains("Windows only"));
}

#[test]
fn the_daemon_stops_on_sigterm() {
    let dir = site();
    std::fs::write(dir.path().join("html/a.txt"), "hello").unwrap();
    let cfg = config(dir.path(), "");
    // Bad configuration: exit 2 before listening.
    let bad = dir.path().join("bad.toml");
    std::fs::write(&bad, "jobs = \"x\"\n").unwrap();
    assert_eq!(run(&["--config", bad.to_str().unwrap()]).status.code(), Some(2));
    // A port in use: exit 1.
    let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let o = run(&[
        "--config",
        cfg.to_str().unwrap(),
        "--listen",
        &busy.local_addr().unwrap().to_string(),
    ]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains("cannot listen on"));
    drop(busy);

    let mut child = Command::new(BIN)
        .args(["run", "--config", cfg.to_str().unwrap()])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let started = lines.next().unwrap().unwrap();
    assert!(started.contains("on 127.0.0.1:0 (local)"), "{started}");
    #[cfg(unix)]
    {
        // SAFETY: a plain signal to our own child.
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGHUP) };
        std::thread::sleep(Duration::from_millis(100));
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
        let status = child.wait().unwrap();
        assert_eq!(status.code(), Some(0));
        let rest: Vec<String> = lines.map_while(Result::ok).collect();
        assert!(
            rest.iter().any(|l| l.contains("server.stop") || l.contains("stop")),
            "{rest:?}"
        );
    }
    #[cfg(not(unix))]
    {
        let _ = child.kill();
    }
}
