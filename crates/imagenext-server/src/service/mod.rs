//! `service install | uninstall`: show the plan, ask `Proceed? [y/N]`, check
//! every step, then act (undoing on failure). See
//! `docs/en/reference/system-changes.md`.
//!
//! | System | What |
//! |---|---|
//! | Linux | `/etc/systemd/system/imagenext-server.service` ([`systemd`]) |
//! | FreeBSD | `/usr/local/etc/rc.d/imagenext_server` + `sysrc` ([`rcd`]) |
//! | Windows | the `imagenext-server` Windows service, `LocalService` ([`windows`]) |

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use imagenext_core::exit;

#[cfg(unix)]
pub mod access;
#[cfg(unix)]
#[cfg_attr(not(target_os = "freebsd"), allow(dead_code))]
pub mod rcd;
#[cfg(unix)]
#[cfg_attr(not(any(target_os = "linux", target_os = "freebsd")), allow(dead_code))]
pub mod systemd;
#[cfg(windows)]
pub mod windows;

/// The systemd unit template the package ships and `service install` writes.
pub const UNIT_TEMPLATE: &str = include_str!("../../../../packaging/files/server/imagenext-server.service.in");
/// The rc.d script template.
pub const RCD_TEMPLATE: &str = include_str!("../../../../packaging/files/server/imagenext_server.in");

/// The first line of what `service install` writes; what a package installs
/// says `Installed by the imagenext-server package`.
pub const WRITTEN_MARKER: &str = "Written by `imagenext-server service install`; removed by `service uninstall`.";
pub const PACKAGE_MARKER: &str = "Installed by the imagenext-server package.";

/// Fills a template: `@MARKER@`, `@BIN@`, `@CONFIG@`, `@USER@`, `@GROUP@`.
pub fn render(template: &str, marker: &str, bin: &Path, config: &Path, user: &str, group: &str) -> String {
    template
        .replace("@MARKER@", marker)
        .replace("@BIN@", &bin.display().to_string())
        .replace("@CONFIG@", &config.display().to_string())
        .replace("@USER@", user)
        .replace("@GROUP@", group)
}

/// Options of `service install | uninstall`.
#[derive(Debug, Clone)]
pub struct Opts {
    pub config: PathBuf,
    pub user: Option<String>,
    pub yes: bool,
    pub dry_run: bool,
    pub json: bool,
}

/// One check before acting.
#[derive(Debug, Clone)]
pub struct Check {
    pub ok: bool,
    pub text: String,
    pub hint: Option<String>,
}

impl Check {
    pub fn ok(text: impl Into<String>) -> Check {
        Check {
            ok: true,
            text: text.into(),
            hint: None,
        }
    }
    pub fn fail(text: impl Into<String>, hint: impl Into<String>) -> Check {
        Check {
            ok: false,
            text: text.into(),
            hint: Some(hint.into()).filter(|h: &String| !h.is_empty()),
        }
    }
    pub fn from(ok: bool, good: impl Into<String>, bad: impl Into<String>, hint: impl Into<String>) -> Check {
        if ok {
            Check::ok(good)
        } else {
            Check::fail(bad, hint)
        }
    }
}

type Act = Box<dyn FnOnce() -> Result<(), String>>;
type Undo = Box<dyn FnOnce()>;

/// One step of a plan.
pub struct Step {
    pub text: String,
    pub detail: Vec<String>,
    act: Act,
    /// Registered once `act` succeeded.
    undo: Option<Undo>,
}

impl Step {
    pub fn new(text: impl Into<String>, act: impl FnOnce() -> Result<(), String> + 'static) -> Step {
        Step {
            text: text.into(),
            detail: Vec::new(),
            act: Box::new(act),
            undo: None,
        }
    }
    pub fn detail(mut self, d: Vec<String>) -> Step {
        self.detail = d;
        self
    }
    pub fn undo(mut self, u: impl FnOnce() + 'static) -> Step {
        self.undo = Some(Box::new(u));
        self
    }
}

pub struct Change {
    pub steps: Vec<Step>,
    /// "It will not …" lines.
    pub wont: Vec<String>,
    pub checks: Box<dyn FnOnce() -> Vec<Check>>,
    pub done: String,
}

pub enum Planned {
    /// Nothing to do (exit 0).
    Nothing(String),
    Change(Change),
    /// Cannot even plan (exit 5, nothing changed).
    Refused(String),
}

/// The answer to `Proceed? [y/N]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// No terminal to ask on (and no `--yes`): print the plan and stop.
    NoTerminal,
    Yes,
    No,
}

/// Asks on the terminal (the default of [`execute`]).
pub fn ask_terminal() -> Answer {
    if !std::io::stdin().is_terminal() {
        return Answer::NoTerminal;
    }
    print!("Proceed? [y/N] ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    let _ = std::io::stdin().lock().read_line(&mut answer);
    let a = answer.trim().to_ascii_lowercase();
    if a == "y" || a == "yes" {
        Answer::Yes
    } else {
        Answer::No
    }
}

/// What the service planners ask the system: root, commands (`systemctl`,
/// `sysrc`, `service`). [`RealSystem`] asks the running system; tests pass a
/// fake through [`Host`].
pub trait System: Send + Sync {
    fn is_root(&self) -> bool;
    /// Runs a command that changes something; `Err` with its output when it fails.
    fn run(&self, cmd: &str, args: &[&str]) -> Result<(), String>;
    /// Runs a command that only answers: its trimmed stdout when it succeeds.
    fn query(&self, cmd: &str, args: &[&str]) -> Option<String>;
}

/// The running system.
pub struct RealSystem;

impl System for RealSystem {
    fn is_root(&self) -> bool {
        imagenext_core::perms::is_root()
    }
    fn run(&self, cmd: &str, args: &[&str]) -> Result<(), String> {
        run_cmd(cmd, args)
    }
    fn query(&self, cmd: &str, args: &[&str]) -> Option<String> {
        let o = std::process::Command::new(cmd).args(args).output().ok()?;
        o.status
            .success()
            .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
    }
}

/// Where and on what the service planners act: the system, a prefix for the
/// absolute system paths (`/` for real), the platform (site directories) and
/// the binary written into the unit.
#[derive(Clone)]
pub struct Host {
    pub sys: std::sync::Arc<dyn System>,
    pub prefix: PathBuf,
    pub platform: imagenext_core::Platform,
    /// `None`: the running executable.
    pub bin: Option<PathBuf>,
}

impl Host {
    /// The running system.
    pub fn real() -> Host {
        Host {
            sys: std::sync::Arc::new(RealSystem),
            prefix: PathBuf::from("/"),
            platform: imagenext_core::Platform::current(),
            bin: None,
        }
    }

    /// An absolute system path (`/etc/...`) under the prefix.
    pub fn path(&self, abs: &str) -> PathBuf {
        self.prefix.join(abs.trim_start_matches('/'))
    }

    /// The binary for the unit / script: the running one, else `fallback`.
    pub fn bin_or(&self, fallback: &str) -> PathBuf {
        match &self.bin {
            Some(b) => b.clone(),
            None => std::env::current_exe()
                .and_then(|p| p.canonicalize())
                .unwrap_or_else(|_| PathBuf::from(fallback)),
        }
    }
}

/// Runs a plan: print, ask, check, act. Returns the exit code.
pub fn execute(p: Planned, opts: &Opts) -> i32 {
    execute_with(p, opts, &mut ask_terminal)
}

/// [`execute`] with the question answered by `ask` (called only without
/// `--yes` and `--dry-run`).
pub fn execute_with(p: Planned, opts: &Opts, ask: &mut dyn FnMut() -> Answer) -> i32 {
    let c = match p {
        Planned::Nothing(msg) => {
            if opts.json {
                println!("{}", serde_json::json!({"result": "nothing", "message": msg}));
            } else {
                println!("{msg}");
            }
            return exit::OK;
        }
        Planned::Refused(msg) => {
            if opts.json {
                println!("{}", serde_json::json!({"result": "refused", "message": msg}));
            } else {
                eprintln!("{msg}");
                eprintln!("Nothing was changed.");
            }
            return exit::NOT_CHANGED;
        }
        Planned::Change(c) => c,
    };
    if !opts.json {
        println!("This will:");
        for (i, s) in c.steps.iter().enumerate() {
            println!("  {}. {}", i + 1, s.text);
            for d in &s.detail {
                println!("       {d}");
            }
        }
        for w in &c.wont {
            println!("{w}");
        }
    }
    let plan_json = || {
        c.steps
            .iter()
            .map(|s| serde_json::json!({"step": s.text, "detail": s.detail}))
            .collect::<Vec<_>>()
    };
    if !opts.dry_run && !opts.yes {
        match ask() {
            Answer::NoTerminal => {
                if opts.json {
                    println!(
                        "{}",
                        serde_json::json!({"result": "not-confirmed", "plan": plan_json(), "message": "no terminal: rerun with --yes"})
                    );
                } else {
                    println!("No terminal to ask: rerun with --yes to proceed. Nothing was changed.");
                }
                return exit::NOT_CHANGED;
            }
            Answer::No => {
                println!("Nothing was changed.");
                return exit::NOT_CHANGED;
            }
            Answer::Yes => {}
        }
    }
    let checks = (c.checks)();
    let all_ok = checks.iter().all(|c| c.ok);
    if opts.json {
        let j = serde_json::json!({
            "plan": plan_json(),
            "checks": checks.iter().map(|c| serde_json::json!({"ok": c.ok, "check": c.text, "hint": c.hint})).collect::<Vec<_>>(),
            "dry_run": opts.dry_run,
        });
        if opts.dry_run || !all_ok {
            println!("{j}");
            return if all_ok { exit::OK } else { exit::NOT_CHANGED };
        }
    } else {
        println!("Checking:");
        for ch in &checks {
            println!("  {:<5} {}", if ch.ok { "ok" } else { "FAIL" }, ch.text);
            if let (false, Some(h)) = (ch.ok, &ch.hint) {
                println!("        {h}");
            }
        }
        if !all_ok {
            println!("Nothing was changed.");
            return exit::NOT_CHANGED;
        }
        if opts.dry_run {
            println!("Dry run: nothing was changed.");
            return exit::OK;
        }
    }
    let mut done: Vec<Undo> = Vec::new();
    for s in c.steps {
        match (s.act)() {
            Ok(()) => {
                if let Some(u) = s.undo {
                    done.push(u);
                }
            }
            Err(e) => {
                eprintln!("Failed: {}: {e}", s.text);
                for u in done.into_iter().rev() {
                    u();
                }
                eprintln!("The steps already made were undone.");
                return exit::RUNTIME;
            }
        }
    }
    if opts.json {
        println!("{}", serde_json::json!({"result": "done", "message": c.done}));
    } else {
        println!("{}", c.done);
    }
    exit::OK
}

/// The user the service runs as when `--user` is not given: the web
/// server's (`www-data`, `apache` …; FreeBSD `www`).
pub fn default_user() -> String {
    #[cfg(target_os = "freebsd")]
    {
        "www".to_string()
    }
    #[cfg(windows)]
    {
        "LocalService".to_string()
    }
    #[cfg(all(unix, not(target_os = "freebsd")))]
    {
        if cfg!(target_os = "linux") {
            for u in ["www-data", "apache", "nginx", "http"] {
                if imagenext_core::perms::lookup_user(u).is_ok() {
                    return u.to_string();
                }
            }
            return "www-data".to_string();
        }
        std::env::var("USER").unwrap_or_else(|_| "nobody".into())
    }
}

/// The user `prepare` hands the site's directory to: `--user`, else the
/// service's own user (systemd sets `$USER` from `User=` also for
/// `ExecStartPre=+`), else the web server's user. Without root, nobody
/// (directories are created as the running user).
pub fn prepare_user(option: Option<&str>) -> Option<String> {
    if let Some(u) = option {
        return Some(u.to_string());
    }
    if !imagenext_core::perms::is_root() {
        return None;
    }
    match std::env::var("USER") {
        Ok(u) if !u.is_empty() && u != "root" => Some(u),
        _ => Some(default_user()),
    }
}

pub fn install(opts: &Opts) -> i32 {
    #[cfg(target_os = "linux")]
    return execute(systemd::plan_install(opts, &Host::real()), opts);
    #[cfg(target_os = "freebsd")]
    return execute(rcd::plan_install(opts, &Host::real()), opts);
    #[cfg(windows)]
    return execute(windows::plan_install(opts), opts);
    #[allow(unreachable_code)]
    {
        let _ = opts;
        eprintln!(
            "imagenext-server: there is no service on this system (macOS is for testing): run it in the foreground."
        );
        exit::NOT_CHANGED
    }
}

pub fn uninstall(opts: &Opts) -> i32 {
    #[cfg(target_os = "linux")]
    return execute(systemd::plan_uninstall(opts, &Host::real()), opts);
    #[cfg(target_os = "freebsd")]
    return execute(rcd::plan_uninstall(opts, &Host::real()), opts);
    #[cfg(windows)]
    return execute(windows::plan_uninstall(opts), opts);
    #[allow(unreachable_code)]
    {
        let _ = opts;
        eprintln!("imagenext-server: there is no service on this system (macOS is for testing).");
        exit::NOT_CHANGED
    }
}

/// Lines that differ between two texts (for a "replace" step).
pub fn changed_lines(old: &str, new: &str) -> Vec<String> {
    let o: Vec<&str> = old.lines().collect();
    let n: Vec<&str> = new.lines().collect();
    let mut out = Vec::new();
    for l in &o {
        if !n.contains(l) {
            out.push(format!("- {l}"));
        }
    }
    for l in &n {
        if !o.contains(l) {
            out.push(format!("+ {l}"));
        }
    }
    out
}

/// Writes `path` with `content` and `mode`; the undo restores what was there.
#[cfg(unix)]
pub fn write_file_step(text: String, path: PathBuf, content: String, mode: u32, detail: Vec<String>) -> Step {
    let previous = std::fs::read(&path).ok();
    let p2 = path.clone();
    Step::new(text, move || {
        use std::os::unix::fs::PermissionsExt;
        let tmp = path.with_extension("imagenext-tmp");
        std::fs::write(&tmp, content.as_bytes()).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode)).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))
    })
    .detail(detail)
    .undo(move || match previous {
        Some(b) => {
            let _ = std::fs::write(&p2, b);
        }
        None => {
            let _ = std::fs::remove_file(&p2);
        }
    })
}

/// Runs a command; `Err` with its output when it fails.
pub fn run_cmd(cmd: &str, args: &[&str]) -> Result<(), String> {
    let out = std::process::Command::new(cmd)
        .args(args)
        .output()
        .map_err(|e| format!("{cmd}: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{cmd} {}: {}{}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim(),
            String::from_utf8_lossy(&out.stdout).trim()
        ))
    }
}

/// The steps that create the site's directories (as `prepare` does), with
/// an undo that removes the ones created (when still empty).
pub fn prepare_step(cfg: &imagenext_core::Config, platform: &imagenext_core::Platform, user: &str) -> Option<Step> {
    let plan = imagenext_core::prepare::prepare_site(cfg, platform, None, true).ok()?;
    let created = plan.created.clone();
    let dirs = imagenext_core::prepare::site_dirs(cfg, platform);
    let text = if created.is_empty() {
        format!("hand {} to {user}", platform.site_dir(&cfg.site).display())
    } else {
        format!("create {} owned by {user}", platform.site_dir(&cfg.site).display())
    };
    let detail: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
    let (cfg, platform, user) = (cfg.clone(), platform.clone(), user.to_string());
    #[cfg(windows)]
    let user_for_prepare: Option<String> = None;
    #[cfg(not(windows))]
    let user_for_prepare = Some(user.clone());
    let site = platform.site_dir(&cfg.site);
    let _ = &site;
    Some(
        Step::new(text, move || {
            imagenext_core::prepare::prepare_site(&cfg, &platform, user_for_prepare.as_deref(), false)
                .map(|_| ())
                .map_err(|e| e.to_string())?;
            #[cfg(windows)]
            windows::grant_local_service(&site)?;
            let _ = user;
            Ok(())
        })
        .detail(detail)
        .undo(move || {
            for d in created.iter().rev() {
                let _ = std::fs::remove_dir(d);
            }
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packaged(name: &str) -> String {
        std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../packaging/files/server")
                .join(name),
        )
        .unwrap()
    }

    /// The files the packages ship are the templates filled in: keep them in step.
    #[test]
    fn packaged_files_match_the_templates() {
        let unit = |user: &str| {
            render(
                UNIT_TEMPLATE,
                PACKAGE_MARKER,
                Path::new("/usr/bin/imagenext-server"),
                Path::new("/etc/imagenext/server.toml"),
                user,
                user,
            )
        };
        assert_eq!(packaged("imagenext-server.service"), unit("www-data"));
        assert_eq!(packaged("imagenext-server.rhel.service"), unit("apache"));
        let rcd = render(
            RCD_TEMPLATE,
            PACKAGE_MARKER,
            Path::new("/usr/local/bin/imagenext-server"),
            Path::new("/usr/local/etc/imagenext/server.toml"),
            "www",
            "www",
        );
        assert_eq!(packaged("imagenext_server"), rcd);
        assert!(unit("www-data")
            .contains("ExecStartPre=+/usr/bin/imagenext-server prepare --config /etc/imagenext/server.toml"));
        assert!(!unit("x").contains('@'), "every placeholder is filled");
    }

    /// The default settings the packages install are valid.
    #[test]
    fn packaged_settings_are_valid() {
        use imagenext_core::platform::Os;
        for (file, os) in [("server.toml", Os::Linux), ("server.toml.sample", Os::FreeBsd)] {
            let c = imagenext_core::Config::parse(
                imagenext_core::Form::Server,
                &packaged(file),
                Path::new("/etc/imagenext"),
                &imagenext_core::Platform::for_os(os),
            )
            .unwrap_or_else(|e| panic!("{file}: {e}"));
            assert!(c.server.unwrap().origin.is_none());
        }
    }

    #[test]
    fn replaced_lines() {
        assert_eq!(changed_lines("a\nb\n", "a\nc\n"), vec!["- b", "+ c"]);
    }
}

#[cfg(all(test, unix))]
mod fake_tests;
