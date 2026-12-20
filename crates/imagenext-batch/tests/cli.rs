//! imagenext-batch as a user runs it: every command on a temporary site,
//! exit codes, `--json`, `--quiet`, `last-run.json`, the generated rules and
//! units. HOME points into the test's directory so nothing outside it is
//! written; `--state` keeps the state next to the site.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use imagenext_core::{exit, Config, Logger};
use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_imagenext-batch");

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../imagenext-codec/testdata")
}

struct Site {
    dir: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
}

/// `html/img/{a.jpg,b.png}`, a page and a hidden file.
fn site() -> Site {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("html");
    std::fs::create_dir_all(root.join("img")).unwrap();
    std::fs::copy(fixtures().join("small-128x128.jpg"), root.join("img/a.jpg")).unwrap();
    std::fs::copy(fixtures().join("small-128x128.png"), root.join("img/b.png")).unwrap();
    std::fs::write(root.join("index.html"), "<html>").unwrap();
    std::fs::write(root.join(".hidden.jpg"), "x").unwrap();
    Site {
        state: dir.path().join("state"),
        dir,
        root,
    }
}

impl Site {
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.args(args)
            .env("HOME", self.dir.path().join("home"))
            .env_remove("IMAGENEXT_CONFIG")
            .current_dir(self.dir.path());
        c
    }

    /// With `--root <root> --state <state>` before `args`.
    fn run(&self, args: &[&str]) -> Got {
        let root = self.root.display().to_string();
        let state = self.state.display().to_string();
        let mut all = vec!["--root", &root, "--state", &state];
        all.extend_from_slice(args);
        Got::from(self.cmd(&all).output().unwrap())
    }

    fn config(&self, extra: &str) -> PathBuf {
        let p = self.dir.path().join("batch.toml");
        std::fs::write(
            &p,
            format!("root = \"html\"\nstate_dir = \"state\"\nmin_free = \"0\"\nrecords_map_size_mb = 16\n{extra}"),
        )
        .unwrap();
        p
    }

    fn cache(&self, p: &str) -> PathBuf {
        self.root.join("imagenext").join(p)
    }
}

struct Got {
    code: i32,
    stdout: String,
    stderr: String,
}

impl From<Output> for Got {
    fn from(o: Output) -> Got {
        Got {
            code: o.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        }
    }
}

impl Got {
    fn json(&self) -> Value {
        serde_json::from_str(&self.stdout).unwrap_or_else(|e| panic!("{e}: {}\n{}", self.stdout, self.stderr))
    }

    fn ok(self) -> Got {
        assert_eq!(self.code, 0, "stdout: {}\nstderr: {}", self.stdout, self.stderr);
        self
    }
}

#[test]
fn help_version_and_usage_errors() {
    let s = site();
    let h = Got::from(s.cmd(&["--help"]).output().unwrap()).ok();
    assert!(h.stdout.contains("exit codes: 0 ok"), "{}", h.stdout);
    let default = if cfg!(target_os = "freebsd") {
        "/usr/local/etc/imagenext/batch.toml"
    } else if cfg!(target_os = "macos") {
        "$(brew --prefix)/etc/imagenext/batch.toml"
    } else if cfg!(windows) {
        "%ProgramData%\\imagenext\\batch.toml"
    } else {
        "/etc/imagenext/batch.toml"
    };
    assert!(h.stdout.contains(default), "{}", h.stdout);
    let h = Got::from(s.cmd(&["run", "--help"]).output().unwrap()).ok();
    assert!(
        h.stdout.contains("--max-time") && h.stdout.contains("--user"),
        "{}",
        h.stdout
    );

    let v = Got::from(s.cmd(&["version", "--json"]).output().unwrap()).ok();
    let j = v.json();
    assert_eq!(j["package"], "imagenext-batch");
    assert_eq!(j["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(j["cache_layout"], imagenext_core::settings::LAYOUT_VERSION);
    let l = Got::from(s.cmd(&["llm"]).output().unwrap()).ok();
    assert!(l.stdout.contains("imagenext-batch"));

    // No command, unknown target: usage errors, exit 2.
    assert_eq!(Got::from(s.cmd(&[]).output().unwrap()).code, exit::CONFIG);
    assert_eq!(
        Got::from(s.cmd(&["gen", "apache"]).output().unwrap()).code,
        exit::CONFIG
    );
    // --cache / --state need --root.
    let g = Got::from(s.cmd(&["--cache", "c", "status"]).output().unwrap());
    assert_eq!(g.code, exit::CONFIG);
    assert!(g.stderr.contains("--cache and --state need --root"), "{}", g.stderr);
    // No file at the default place.
    let g = Got::from(
        s.cmd(&["--config", "missing.toml", "status", "--json"])
            .output()
            .unwrap(),
    );
    assert_eq!(g.code, exit::CONFIG);
    assert_eq!(g.json()["exit_code"], exit::CONFIG);
}

#[test]
fn run_converts_writes_last_run_and_is_fresh_the_second_time() {
    let s = site();
    let g = s.run(&["run", "--json"]).ok();
    let j = g.json();
    assert_eq!(j["converted"], 2, "{j}");
    assert_eq!(j["exit_code"], 0);
    assert!(s.cache("img/a.jpg.webp").exists() || s.cache("img/a.jpg.webp.none").exists());
    assert!(!s.cache(".hidden.jpg.webp").exists() && !s.cache(".hidden.jpg.avif").exists());
    let last: Value = serde_json::from_str(&std::fs::read_to_string(s.state.join("last-run.json")).unwrap()).unwrap();
    assert_eq!(last["program"], "imagenext-batch");
    assert_eq!(last["converted"], 2);

    let g = s.run(&["run"]).ok();
    assert!(
        g.stdout.contains("converted 0 originals") && g.stdout.contains("(2 up to date)"),
        "{}",
        g.stdout
    );
    // --quiet: nothing on stdout.
    let g = s.run(&["--quiet", "run"]).ok();
    assert!(g.stdout.is_empty(), "{}", g.stdout);
}

#[test]
fn max_time_and_lock_exit_codes() {
    let s = site();
    let g = s.run(&["run", "--max-time", "0"]);
    assert_eq!(g.code, exit::INCOMPLETE, "{} {}", g.stdout, g.stderr);
    assert!(g.stdout.contains("stopped at --max-time"), "{}", g.stdout);
    let g = s.run(&["run", "--max-time", "soon"]);
    assert_eq!(g.code, exit::CONFIG);
    assert!(g.stderr.contains("--max-time"), "{}", g.stderr);

    // Another run holds worker.lock.
    let cfg = Config::from_root(&s.root, None, Some(&s.state)).unwrap();
    let lock = imagenext_worker::lock_site(&cfg, &Logger::null()).unwrap();
    let g = s.run(&["run", "--json"]);
    assert_eq!(g.code, exit::LOCKED, "{}", g.stderr);
    assert!(g.stderr.contains("another run or imagenext-watch"), "{}", g.stderr);
    drop(lock);
    s.run(&["run", "--jobs", "2"]).ok();
}

#[test]
fn convert_paths() {
    let s = site();
    let abs = s.root.join("img/b.png").display().to_string();
    let g = s.run(&[
        "convert",
        "--json",
        "img/a.jpg",
        &abs,
        "/img/a.jpg",
        "index.html",
        "img/gone.jpg",
        "/elsewhere/x.jpg",
    ]);
    assert_eq!(g.code, exit::CONFIG, "an invalid path: {}", g.stderr);
    let j = g.json();
    let results: Vec<&str> = j["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["result"].as_str().unwrap())
        .collect();
    assert_eq!(
        results,
        ["converted", "converted", "fresh", "out_of_scope", "missing", "invalid"],
        "{j}"
    );
    assert!(g.stderr.contains("not inside root"), "{}", g.stderr);
    // Fresh until --force.
    let g = s.run(&["convert", "img/a.jpg"]).ok();
    assert!(g.stdout.contains("img/a.jpg: up to date"), "{}", g.stdout);
    let g = s.run(&["convert", "--force", "img/a.jpg"]).ok();
    assert!(g.stdout.contains("img/a.jpg: webp "), "{}", g.stdout);
}

#[test]
fn explain_status_check() {
    let s = site();
    let g = s
        .run(&["explain", "--json", "/img/a.jpg?v=1", "--accept", "image/webp"])
        .ok();
    let j = g.json();
    assert_eq!(j["rel"], "img/a.jpg");
    assert_eq!(j["accepts"]["webp"], true);
    assert_eq!(j["in_scope"], true);
    let g = s.run(&["explain", "/../etc/passwd"]);
    assert_eq!(g.code, exit::CONFIG, "{}", g.stderr);

    let j = s.run(&["status", "--json"]).ok().json();
    assert_eq!(j["originals"], 2, "{j}");
    assert_eq!(j["unconverted"], 2);
    assert_eq!(j["last_run"], Value::Null);
    s.run(&["run"]).ok();
    let j = s.run(&["status", "--json"]).ok().json();
    assert_eq!(j["unconverted"], 0, "{j}");
    assert_eq!(j["last_run"]["program"], "imagenext-batch");
    let g = s.run(&["status"]).ok();
    assert!(g.stdout.contains("2 originals"), "{}", g.stdout);

    let j = s.run(&["check", "--json"]).ok().json();
    assert_eq!(j["ok"], true, "{j}");
    let g = s.run(&["check"]).ok();
    assert!(g.stdout.starts_with("Checking --root "), "{}", g.stdout);
    assert!(g.stdout.contains("All checks passed"), "{}", g.stdout);
}

#[test]
fn reset_asks_checks_and_removes() {
    let s = site();
    s.run(&["run"]).ok();
    let g = s.run(&["reset", "--dry-run", "--json"]).ok();
    assert_eq!(g.json()["result"], "dry_run");
    // No terminal (the test's stdin) and no --yes: plan only, exit 5.
    let g = s.run(&["reset"]);
    assert_eq!(g.code, exit::NOT_CHANGED, "{}", g.stdout);
    assert!(
        g.stdout.contains("This will:") && g.stdout.contains("No terminal to ask"),
        "{}",
        g.stdout
    );
    let g = s.run(&["reset", "--yes"]).ok();
    assert!(g.stdout.contains("Done. Removed"), "{}", g.stdout);
    assert!(!s.cache("img/a.jpg.webp").exists() && !s.cache("img/a.jpg.webp.none").exists());
    assert!(s.root.join("img/a.jpg").exists());
}

#[test]
fn a_configuration_file_and_the_environment() {
    let s = site();
    let p = s.config("policy = \"webp\"\n");
    let j = Got::from(
        s.cmd(&["status", "--json"])
            .env("IMAGENEXT_CONFIG", &p)
            .output()
            .unwrap(),
    )
    .ok()
    .json();
    assert_eq!(j["policy"], "webp", "{j}");
    // --config with --root is refused.
    let root = s.root.display().to_string();
    let g = Got::from(
        s.cmd(&["--config", p.to_str().unwrap(), "--root", &root, "status"])
            .output()
            .unwrap(),
    );
    assert_eq!(g.code, exit::CONFIG);
}

#[test]
fn gen_rules_and_units() {
    let s = site();
    let g = s.run(&["gen", "nginx"]).ok();
    assert!(g.stdout.contains("/imagenext/"), "{}", g.stdout);
    let g = s.run(&["gen", "nginx", "--split"]).ok();
    assert!(
        g.stdout.contains("# ---- imagenext-map.conf ----") && g.stdout.contains("# ---- imagenext-location.conf ----"),
        "{}",
        g.stdout
    );
    let out = s.dir.path().join("out");
    let g = s
        .run(&["gen", "nginx", "--split", "--out", out.to_str().unwrap(), "--json"])
        .ok();
    assert_eq!(g.json()["written"].as_array().unwrap().len(), 2);
    assert!(out.join("imagenext-map.conf").exists() && out.join("imagenext-location.conf").exists());
    let g = s.run(&["gen", "htaccess", "--base", "/blog/"]).ok();
    assert!(g.stdout.contains("/blog/"), "{}", g.stdout);
    let g = s.run(&["gen", "iis", "--json"]).ok();
    assert_eq!(g.json()[0]["name"], "web.config.imagenext");
    let g = s.run(&["gen", "admin-token", "--json"]).ok();
    let j = g.json();
    assert!(j["token"].as_str().unwrap().len() > 20);
    assert!(j["config_php"]
        .as_str()
        .unwrap()
        .contains(j["sha256"].as_str().unwrap()));

    // systemd for the running user (exists, can read the root and write the cache).
    let me = imagenext_cli::access::Account::current().name;
    let g = s.run(&["gen", "systemd", "--user", &me]).ok();
    assert!(g.stdout.contains(&format!("User={me}")), "{}", g.stdout);
    assert!(
        g.stdout.contains("--root"),
        "the unit selects the same site: {}",
        g.stdout
    );
    // The timer alone names no user: no check of the default user (which
    // may not exist on this machine).
    let g = s
        .run(&["gen", "systemd", "--timer", "--user", "no-such-user-imagenext"])
        .ok();
    assert!(g.stdout.contains("[Timer]"), "{}", g.stdout);
    let units = s.dir.path().join("units");
    s.run(&["gen", "systemd", "--user", &me, "--out", units.to_str().unwrap()])
        .ok();
    assert!(units.join("imagenext-batch.service").exists() && units.join("imagenext-batch.timer").exists());
    // A user that does not exist: refused with a hint, exit 2 (Windows has no such check).
    #[cfg(unix)]
    {
        let g = s.run(&["gen", "systemd", "--user", "no-such-user-imagenext"]);
        assert_eq!(g.code, exit::CONFIG);
        assert!(g.stderr.contains("choose another user with --user"), "{}", g.stderr);
    }
}
