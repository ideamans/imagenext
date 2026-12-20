//! `imagenext-server check`: is the configuration valid, and can this user
//! run the daemon with it? Prints one line per item; changes nothing.
//! Exit code: 0 all good (warnings allowed), 2 the configuration is invalid,
//! 1 something else would stop the daemon.

use std::path::Path;
use std::time::Duration;

use imagenext_core::config::{Found, Listen};
use imagenext_core::settings::{self, SettingsState};
use imagenext_core::{exit, perms, Config, Error, Size};

use crate::run;

#[derive(Default)]
struct Report {
    fails: usize,
}

impl Report {
    fn ok(&mut self, s: impl AsRef<str>) {
        println!("  ok    {}", s.as_ref());
    }
    fn warn(&mut self, s: impl AsRef<str>, hint: Option<&str>) {
        println!("  warn  {}", s.as_ref());
        if let Some(h) = hint {
            println!("        {h}");
        }
    }
    fn fail(&mut self, s: impl AsRef<str>, hint: Option<&str>) {
        self.fails += 1;
        println!("  FAIL  {}", s.as_ref());
        if let Some(h) = hint {
            println!("        {h}");
        }
    }
}

pub fn check(path: &Path, found: Found, listen: Option<&str>) -> i32 {
    let mut r = Report::default();
    let how = match found {
        Found::Option => "--config",
        Found::Environment => "IMAGENEXT_CONFIG",
        Found::Default => "default",
    };
    println!(
        "imagenext-server {} — checking {} ({how})",
        env!("CARGO_PKG_VERSION"),
        path.display()
    );
    if !path.exists() {
        r.fail(
            format!("{} does not exist", path.display()),
            Some("write it (see server/get-started), or pass --config <path>"),
        );
        return exit::CONFIG;
    }
    let cfg = match run::load(path, listen) {
        Ok(c) => c,
        Err(e) => {
            r.fail(format!("{} is invalid: {e}", path.display()), None);
            return exit::CONFIG;
        }
    };
    r.ok(format!("{} is valid", path.display()));
    let server = cfg.server.as_ref().expect("server settings");
    match &server.origin {
        Some(o) => r.ok(format!(
            "proxy mode: origin {} (Host: {}), revalidate {}s, originals in {}",
            o.url,
            server.origin_host,
            server.revalidate.0,
            cfg.root.display()
        )),
        None => r.ok(format!("local mode: root {}", cfg.root.display())),
    }
    #[cfg(target_os = "linux")]
    if let Some((ok, text, hint)) = unit_user("imagenext-server") {
        if ok {
            r.ok(text);
        } else {
            r.fail(text, Some(&hint));
        }
    }
    check_listen(&mut r, &server.listen);
    if server.origin.is_none() {
        match std::fs::read_dir(&cfg.root) {
            Ok(_) => r.ok(format!("can read {}", cfg.root.display())),
            Err(e) => r.fail(
                format!("cannot read root {}: {e}", cfg.root.display()),
                Some("the service runs as the web server's user, which must be able to read the document root"),
            ),
        }
    }
    let dirs: Vec<(&str, &Path)> = if server.origin.is_some() {
        vec![
            ("root", cfg.root.as_path()),
            ("cache_dir", cfg.cache_dir.as_path()),
            ("state_dir", cfg.state_dir.as_path()),
        ]
    } else {
        vec![
            ("cache_dir", cfg.cache_dir.as_path()),
            ("state_dir", cfg.state_dir.as_path()),
        ]
    };
    for (key, dir) in dirs {
        check_writable(&mut r, key, dir);
    }
    check_settings(&mut r, &cfg);
    if cfg.min_free.0 > 0 {
        match perms::free_space(existing_ancestor(&cfg.cache_dir)) {
            Some(f) if f < cfg.min_free.0 => r.warn(
                format!(
                    "free space {} is below min_free {}: conversions are suspended",
                    Size(f).human(),
                    cfg.min_free
                ),
                None,
            ),
            Some(f) => r.ok(format!("free space {} (min_free {})", Size(f).human(), cfg.min_free)),
            None => {}
        }
    }
    if cfg.short_cache.is_none() && cfg.long_cache.is_none() {
        r.ok("no Cache-Control (short_cache / long_cache unset): fine without a CDN or caching proxy");
    } else if cfg.short_cache.is_none() || cfg.long_cache.is_none() {
        r.warn(
            "only one of short_cache / long_cache is set",
            Some("set both when a CDN or a caching proxy sits in front"),
        );
    }
    if cfg.debug_header {
        r.warn(
            "debug_header = true: X-Imagenext does not vary; do not use it behind a shared cache",
            None,
        );
    }
    if let Some(o) = &server.origin {
        check_origin(&mut r, &cfg, &o.url);
    }
    if r.fails == 0 {
        println!("All checks passed.");
        exit::OK
    } else {
        exit::RUNTIME
    }
}

fn check_listen(r: &mut Report, listen: &Listen) {
    match listen {
        Listen::Tcp(addr) => match std::net::TcpListener::bind(addr.as_str()) {
            Ok(_) => r.ok(format!("can listen on {addr}")),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => r.warn(
                format!("{addr} is in use (is imagenext-server already running?)"),
                None,
            ),
            Err(e) => r.fail(format!("cannot listen on {addr}: {e}"), None),
        },
        Listen::Unix(p) => match p.parent() {
            Some(d) if d.is_dir() => r.ok(format!("unix socket {}", p.display())),
            Some(d) => r.warn(
                format!("{} does not exist yet", d.display()),
                Some("the systemd unit creates /run/imagenext (RuntimeDirectory); elsewhere create it for the service user"),
            ),
            None => {}
        },
    }
}

fn existing_ancestor(p: &Path) -> &Path {
    let mut p = p;
    while !p.exists() {
        match p.parent() {
            Some(x) => p = x,
            None => break,
        }
    }
    p
}

fn selinux_enforcing() -> bool {
    std::fs::read_to_string("/sys/fs/selinux/enforce").is_ok_and(|s| s.trim() == "1")
}

/// Can this user write `dir` (or create it)? Tries it: a temporary file is
/// created and removed, which also catches SELinux and read-only mounts.
fn check_writable(r: &mut Report, key: &str, dir: &Path) {
    let hint_prepare = "run `sudo imagenext-server prepare` (the service does it before it starts), or give the service user write access";
    if !dir.exists() {
        let parent = existing_ancestor(dir);
        let base = imagenext_core::Platform::current().site_base;
        if dir.starts_with(&base) && !try_write(parent) {
            // The usual case right after installing: the unit's `prepare`
            // (root) creates it before the daemon starts.
            r.ok(format!(
                "{key} {} will be created when the service starts (`imagenext-server prepare`)",
                dir.display()
            ));
        } else if try_write(parent) {
            r.ok(format!("{key} {} will be created", dir.display()));
        } else {
            r.warn(
                format!("{key} {} does not exist and this user cannot create it", dir.display()),
                Some(hint_prepare),
            );
        }
        return;
    }
    if try_write(dir) {
        r.ok(format!("can write {key} {}", dir.display()));
    } else if selinux_enforcing() {
        r.fail(
            format!("cannot write {key} {}", dir.display()),
            Some("SELinux is enforcing: label the directory (semanage fcontext -a -t imagenext_var_lib_t '<dir>(/.*)?' && restorecon -R <dir>)"),
        );
    } else {
        r.fail(format!("cannot write {key} {}", dir.display()), Some(hint_prepare));
    }
}

fn try_write(dir: &Path) -> bool {
    let p = dir.join(format!(".imagenext-check-{}", std::process::id()));
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&p) {
        Ok(_) => {
            let _ = std::fs::remove_file(&p);
            true
        }
        Err(_) => false,
    }
}

fn check_settings(r: &mut Report, cfg: &Config) {
    match settings::check(cfg) {
        Ok(SettingsState::Missing) => r.ok("no cache yet (the first start creates it)"),
        Ok(s) => match s.stale_reason() {
            Some(why) => r.warn(
                format!("the cache was built with other conversion settings ({why})"),
                Some("the server resets it when it starts"),
            ),
            None => r.ok(format!("state {} matches cache_dir", cfg.state_dir.display())),
        },
        Err(e @ Error::StateMismatch { .. }) => r.fail(
            e.to_string(),
            Some("set cache_dir to the recorded one, or use another state_dir"),
        ),
        Err(e @ Error::CacheLayout { .. }) => r.fail(
            e.to_string(),
            Some("originals only until `imagenext-batch reset` (or deleting state_dir) makes a new cache"),
        ),
        Err(e) => r.warn(format!("cannot read the state: {e}"), None),
    }
}

fn check_origin(r: &mut Report, cfg: &Config, url: &str) {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(_) => return,
    };
    let proxy = match crate::proxy::Proxy::new(cfg) {
        Ok(p) => p,
        Err(e) => return r.fail(format!("origin client: {e}"), None),
    };
    let timeout = Duration::from_secs(cfg.server.as_ref().map_or(10, |s| s.origin_timeout.0));
    match rt.block_on(proxy.probe(timeout)) {
        Ok(status) => r.ok(format!("origin {url} answers ({status})")),
        Err(e) => r.warn(
            format!("origin {url} does not answer: {e}"),
            Some("requests will get 502 / 504 until it does; check origin and origin_host"),
        ),
    }
}

/// The user of an installed systemd unit must exist (a RHEL package's
/// `User=apache` on a host with nginx only fails with `217/USER`). `None`
/// when the unit is not installed. `(ok, text, hint)`.
#[cfg(target_os = "linux")]
pub fn unit_user(name: &str) -> Option<(bool, String, String)> {
    let unit = format!("{name}.service");
    let u = imagenext_core::platform::systemd_unit_user(&unit, Path::new("/"))?;
    if perms::lookup_user(&u).is_ok() {
        return Some((true, format!("the service runs as {u} ({unit})"), String::new()));
    }
    let alt = ["www-data", "apache", "nginx", "http"]
        .into_iter()
        .find(|c| perms::lookup_user(c).is_ok())
        .unwrap_or("nginx");
    Some((
        false,
        format!("the service runs as {u} (User= of {unit}), which does not exist here: it cannot start (217/USER)"),
        format!(
            "run it as the web server's user with a drop-in: sudo systemctl edit {name}, and add\n          \
             [Service]\n          User={alt}\n          Group={alt}"
        ),
    ))
}
