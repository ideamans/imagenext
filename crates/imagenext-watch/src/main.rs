//! imagenext-watch: a service that converts a site's images to WebP / AVIF
//! seconds after they change, runs inventories on a schedule, and prints the
//! web server rules that serve the variants. Manual: docs/en/watch/.

mod check;
#[cfg(any(target_os = "freebsd", target_os = "macos"))]
mod kq;
mod notifier;
mod schedule;
mod serve;
mod service;
mod svcstate;
#[cfg(test)]
mod testutil;
#[cfg(windows)]
mod winsvc;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use imagenext_cli::load::{self, Failure, Loaded};
use imagenext_cli::{gen, status, system, version, Out, Program};
use imagenext_core::log::{LogLevel, Sink};
use imagenext_core::{exit, Config, Logger, Platform};
use serde_json::json;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const LLM: &str = include_str!("llm.md");

#[cfg(windows)]
const CONFIG_HELP: &str =
    "The configuration file (default: IMAGENEXT_CONFIG, then %ProgramData%\\imagenext\\watch.toml)";
#[cfg(target_os = "freebsd")]
const CONFIG_HELP: &str =
    "The configuration file (default: IMAGENEXT_CONFIG, then /usr/local/etc/imagenext/watch.toml)";
#[cfg(target_os = "macos")]
const CONFIG_HELP: &str =
    "The configuration file (default: IMAGENEXT_CONFIG, then $(brew --prefix)/etc/imagenext/watch.toml)";
#[cfg(not(any(windows, target_os = "freebsd", target_os = "macos")))]
const CONFIG_HELP: &str = "The configuration file (default: IMAGENEXT_CONFIG, then /etc/imagenext/watch.toml)";

#[derive(Parser)]
#[command(
    name = "imagenext-watch",
    version = VERSION,
    about = "Convert a site's images to WebP / AVIF as they change (run without a command: the watcher, as the service runs it).",
    after_help = "Manual: https://imagenext.net/en/watch/ · exit codes: 0 ok, 1 runtime error, 2 usage or configuration, \
                  3 another watcher or run holds the lock, 5 service changed nothing"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[arg(long, global = true, value_name = "PATH", help = CONFIG_HELP)]
    config: Option<PathBuf>,
    /// Images converted in parallel (overrides jobs; the watcher only).
    #[arg(long, global = true)]
    jobs: Option<usize>,
    /// Machine-readable output.
    #[arg(long, global = true)]
    json: bool,
    /// Print only errors on the terminal (a log.file keeps its level).
    #[arg(long, short, global = true)]
    quiet: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Validate the configuration, permissions, notifications, the watch limit and the records.
    Check {
        /// Also check that this user (the web server's) can read the variants.
        #[arg(long, value_name = "USER")]
        web_user: Option<String>,
    },
    /// Print a configuration snippet: nginx, htaccess, iis, systemd.
    Gen {
        #[arg(value_parser = ["nginx", "htaccess", "iis", "systemd"])]
        target: String,
        /// nginx: a map for http { } and a location file for server { }.
        #[arg(long)]
        split: bool,
        /// nginx: write the files into this directory.
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
        /// htaccess: the URL prefix of the root, e.g. /blog/.
        #[arg(long, value_name = "PREFIX")]
        base: Option<String>,
        /// systemd: the service's User / Group (default: the web server's user).
        #[arg(long)]
        user: Option<String>,
    },
    /// Create the site's state directory and cache_dir with root privileges and hand them to the service user.
    Prepare {
        /// The service user (default: $USER as set by systemd, else the web server's user).
        #[arg(long)]
        user: Option<String>,
    },
    /// Register or remove the service (archives and Windows; packages include it).
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },
    /// Counts and savings, unconverted images, free space, the last inventory.
    Status,
    /// The package version, the core and cache layout it uses, and the bundled encoders.
    Version,
    /// A reference written for AI agents (commands, files, pitfalls).
    Llm,
}

#[derive(Subcommand)]
enum ServiceAction {
    /// Register the service (does not start it).
    Install {
        /// The service user (default: the web server's user; Windows: LocalService).
        #[arg(long)]
        user: Option<String>,
        /// Do not ask; the changes are still shown and checked.
        #[arg(long)]
        yes: bool,
        /// Show the changes and run the checks; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Remove the service registered by `service install`.
    Uninstall {
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
    },
    /// (Windows) The entry point of the Windows service.
    #[command(hide = true)]
    Run,
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) => {
            let code = if e.use_stderr() { exit::CONFIG } else { exit::OK };
            let _ = e.print();
            return ExitCode::from(code as u8);
        }
    };
    let out = Out::new(cli.json, cli.quiet);
    let code = match run(&cli, &out) {
        Ok(c) => c,
        Err(f) => out.fail(f.code, f.message),
    };
    ExitCode::from(code.clamp(0, 255) as u8)
}

/// `--quiet` quiets the terminal only: a `log.file` keeps its `log.level`.
pub fn logger(cfg: &Config, quiet: bool) -> Logger {
    let mut c = cfg.clone();
    if quiet && c.log.file.is_none() && c.log.level != LogLevel::Error {
        c.log.level = LogLevel::Error;
    }
    Logger::from_config("watch", &c, Sink::Stderr)
}

fn run(cli: &Cli, out: &Out) -> Result<i32, Failure> {
    let platform = Platform::current();
    let load = || load::watch(cli.config.as_deref(), &platform);
    match &cli.command {
        None => {
            let mut l = load()?;
            if let Some(j) = cli.jobs {
                l.config.jobs = j.max(1);
            }
            let log = logger(&l.config, cli.quiet);
            let stopper = serve::Stopper::default();
            let s2 = stopper.clone();
            let _ = ctrlc::set_handler(move || s2.request());
            let path = l.path.clone().unwrap_or_default();
            Ok(serve::run(l.config, &path, log, stopper, VERSION))
        }
        Some(Command::Version) => Ok(version::print(out, Program::Watch, VERSION)),
        Some(Command::Llm) => {
            print!("{LLM}");
            Ok(0)
        }
        Some(Command::Status) => {
            let l = load()?;
            let c = &l.config;
            let lock = imagenext_worker::worker_lock_path(c);
            let holder = imagenext_core::lock::read_holder(&lock)
                .filter(|h| imagenext_core::lock::stale_reason(&lock, h, std::time::SystemTime::now()).is_none())
                .map(|h| h.pid);
            let r = svcstate::Report::new(svcstate::read(c).as_ref(), holder, std::time::SystemTime::now());
            let lines = r.lines();
            let code = status::run_with(out, Program::Watch, c, Some(("watcher", r.json())));
            if !out.json {
                for (i, line) in lines.iter().enumerate() {
                    // Not running is worth seeing even with --quiet.
                    if i == 0 && r.running {
                        out.line(line);
                    } else {
                        out.always(line);
                    }
                }
            }
            Ok(code)
        }
        Some(Command::Check { web_user }) => {
            let l = load()?;
            Ok(check::run(out, &l, web_user.as_deref(), &platform))
        }
        Some(Command::Gen {
            target,
            split,
            out: dir,
            base,
            user,
        }) => {
            let l = load()?;
            gen_cmd(
                out,
                &l,
                target,
                *split,
                dir.as_deref(),
                base.as_deref(),
                user.as_deref(),
                &platform,
            )
        }
        Some(Command::Prepare { user }) => {
            let l = load()?;
            prepare(out, &l, user.as_deref(), &platform)
        }
        Some(Command::Service { action }) => {
            let l = load()?;
            match action {
                ServiceAction::Install { user, yes, dry_run } => Ok(service::install(
                    out,
                    &l,
                    user.as_deref(),
                    system::Options {
                        yes: *yes,
                        dry_run: *dry_run,
                    },
                    &platform,
                )),
                ServiceAction::Uninstall { yes, dry_run } => Ok(service::uninstall(
                    out,
                    &l,
                    system::Options {
                        yes: *yes,
                        dry_run: *dry_run,
                    },
                    &platform,
                )),
                ServiceAction::Run => run_service(l),
            }
        }
    }
}

#[cfg(windows)]
fn run_service(l: Loaded) -> Result<i32, Failure> {
    winsvc::start(l).map_err(|e| Failure::new(exit::RUNTIME, e))
}

#[cfg(not(windows))]
fn run_service(_l: Loaded) -> Result<i32, Failure> {
    Err(Failure::new(
        exit::CONFIG,
        "service run is the entry point of the Windows service",
    ))
}

/// The service user for `prepare`: `--user`, else `$USER` when systemd set it
/// for `User=` (also for `ExecStartPre=+`), else the web server's user.
fn prepare_user(user: Option<&str>, platform: &Platform) -> Option<String> {
    if let Some(u) = user {
        return Some(u.to_string());
    }
    if let Ok(u) = std::env::var("USER") {
        if !u.is_empty() && u != "root" && load::user_exists(&u) {
            return Some(u);
        }
    }
    let u = load::default_web_user(platform);
    load::user_exists(&u).then_some(u)
}

fn prepare(out: &Out, l: &Loaded, user: Option<&str>, platform: &Platform) -> Result<i32, Failure> {
    let user = if imagenext_core::perms::is_root() {
        prepare_user(user, platform)
    } else {
        // Without root: create what this user can, for itself.
        None
    };
    let done = imagenext_core::prepare::prepare_site(&l.config, platform, user.as_deref(), false)?;
    out.json(&json!({"created": done.created, "handed_over": done.handed_over, "user": user}));
    for c in &done.created {
        out.line(format!("created {}", c.display()));
    }
    if let Some(u) = &user {
        if !done.created.is_empty() || done.handed_over.contains(&l.config.cache_dir) {
            for d in &done.handed_over {
                out.line(format!("handed {} over to {u}", d.display()));
            }
        }
    }
    Ok(0)
}

#[allow(clippy::too_many_arguments)]
fn gen_cmd(
    out: &Out,
    l: &Loaded,
    target: &str,
    split: bool,
    dir: Option<&Path>,
    base: Option<&str>,
    user: Option<&str>,
    platform: &Platform,
) -> Result<i32, Failure> {
    let c = &l.config;
    let print = |files: Vec<(&str, String)>| -> Result<i32, Failure> {
        if let Some(d) = dir {
            std::fs::create_dir_all(d).map_err(|e| Failure::new(exit::RUNTIME, format!("{}: {e}", d.display())))?;
            for (name, text) in &files {
                let p = d.join(name);
                std::fs::write(&p, text).map_err(|e| Failure::new(exit::RUNTIME, format!("{}: {e}", p.display())))?;
                out.line(format!("wrote {}", p.display()));
            }
            return Ok(0);
        }
        if out.json {
            out.json(&json!(files
                .iter()
                .map(|(n, t)| json!({"name": n, "text": t}))
                .collect::<Vec<_>>()));
        } else if files.len() == 1 {
            print!("{}", files[0].1);
        } else {
            for (i, (name, text)) in files.iter().enumerate() {
                if i > 0 {
                    println!();
                }
                println!("# ---- {name} ----");
                print!("{text}");
            }
        }
        Ok(0)
    };
    match target {
        "nginx" => {
            let n = gen::nginx(Program::Watch, c, split);
            match n.map {
                Some(m) => print(vec![("imagenext-map.conf", m), ("imagenext-location.conf", n.server)]),
                None => print(vec![("imagenext.conf", n.server)]),
            }
        }
        "htaccess" => print(vec![(
            ".htaccess.imagenext",
            gen::htaccess(Program::Watch, c, base).map_err(|e| Failure::new(exit::CONFIG, e))?,
        )]),
        "iis" => print(vec![(
            "web.config.imagenext",
            gen::iis(Program::Watch, c).map_err(|e| Failure::new(exit::CONFIG, e))?,
        )]),
        "systemd" => {
            let user = user
                .map(String::from)
                .unwrap_or_else(|| load::default_web_user(platform));
            let problems = service::user_problems(l, &user);
            if !problems.is_empty() {
                let mut msg = format!("{user} cannot run the service:");
                for p in &problems {
                    msg.push_str(&format!("\n  {p}"));
                }
                msg.push_str("\n  choose another user with --user, or fix the permissions");
                return Err(Failure::new(exit::CONFIG, msg));
            }
            print(vec![(
                "imagenext-watch.service",
                gen::watch_unit(&service::unit_args(l, &user)),
            )])
        }
        _ => Err(Failure::new(exit::CONFIG, format!("unknown target {target}"))),
    }
}

#[cfg(test)]
mod packaged {
    //! The files the packages ship (packaging/files) are what the code generates.
    use std::path::{Path, PathBuf};

    fn files() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/files")
    }

    fn unit(user: &str) -> String {
        imagenext_cli::gen::watch_unit(&imagenext_cli::gen::UnitArgs {
            exe: PathBuf::from("/usr/bin/imagenext-watch"),
            config_args: vec!["--config".into(), "/etc/imagenext/watch.toml".into()],
            user: user.into(),
            group: user.into(),
        })
    }

    /// `INX_WRITE_PACKAGING=1 cargo test -p imagenext-watch packaged` rewrites the generated files.
    fn maybe_write(rel: &str, text: &str) {
        if std::env::var_os("INX_WRITE_PACKAGING").is_some() {
            let p = files().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
    }

    #[test]
    fn systemd_units() {
        maybe_write("watch/imagenext-watch.service", &unit("www-data"));
        maybe_write("watch/imagenext-watch.rhel.service", &unit("apache"));
        let deb = std::fs::read_to_string(files().join("watch/imagenext-watch.service")).unwrap();
        assert_eq!(deb, unit("www-data"));
        let rhel = std::fs::read_to_string(files().join("watch/imagenext-watch.rhel.service")).unwrap();
        assert_eq!(rhel, unit("apache"));
    }

    #[test]
    fn rcd_script() {
        maybe_write(
            "watch/imagenext_watch",
            &crate::service::rcd_script(Path::new("/usr/local/bin/imagenext-watch"), true),
        );
        let s = std::fs::read_to_string(files().join("watch/imagenext_watch")).unwrap();
        assert_eq!(
            s,
            crate::service::rcd_script(Path::new("/usr/local/bin/imagenext-watch"), true)
        );
    }

    #[test]
    fn default_configs_load() {
        use imagenext_core::platform::Os;
        use imagenext_core::{Config, Form, Platform};
        for (f, os, form) in [
            ("watch/watch.toml", Os::Linux, Form::Watch),
            ("batch/batch.toml", Os::Linux, Form::Batch),
            ("watch/watch.toml.sample", Os::FreeBsd, Form::Watch),
            ("batch/batch.toml.sample", Os::FreeBsd, Form::Batch),
            #[cfg(windows)]
            ("watch/watch.windows.toml", Os::Windows, Form::Watch),
            #[cfg(windows)]
            ("batch/batch.windows.toml", Os::Windows, Form::Batch),
        ] {
            let text = std::fs::read_to_string(files().join(f)).unwrap();
            Config::parse(form, &text, Path::new("/etc/imagenext"), &Platform::for_os(os))
                .unwrap_or_else(|e| panic!("{f}: {e}"));
        }
    }
}

#[cfg(test)]
mod commands {
    use super::*;
    use crate::testutil::Site;
    use clap::CommandFactory;

    fn cli(site: &Site, args: &[&str]) -> Cli {
        let mut v = vec!["imagenext-watch", "--config", site.toml.to_str().unwrap()];
        v.extend_from_slice(args);
        Cli::try_parse_from(v).unwrap()
    }

    fn quiet() -> Out {
        Out::new(true, true)
    }

    #[test]
    fn help_names_this_systems_config_file() {
        let help = Cli::command().render_long_help().to_string();
        assert!(help.contains(CONFIG_HELP), "{help}");
        assert!(CONFIG_HELP.contains("watch.toml"));
        if cfg!(target_os = "linux") {
            assert!(CONFIG_HELP.contains("/etc/imagenext/watch.toml"));
        }
        for sub in ["check", "gen", "prepare", "service", "status", "version", "llm"] {
            assert!(help.contains(sub), "{sub}");
        }
        assert!(!help.contains("  run  "), "service run is hidden");
        // Usage errors are errors; --help is not.
        let e = Cli::try_parse_from(["imagenext-watch", "gen", "apache"]).err().unwrap();
        assert!(e.use_stderr());
        let e = Cli::try_parse_from(["imagenext-watch", "--help"]).err().unwrap();
        assert!(!e.use_stderr());
    }

    #[test]
    fn printing_commands() {
        let site = Site::new("");
        let out = quiet();
        for args in [
            &["version"][..],
            &["llm"],
            &["status"],
            &["gen", "nginx"],
            &["gen", "htaccess", "--base", "/blog/"],
            &["gen", "iis"],
        ] {
            assert_eq!(run(&cli(&site, args), &out).unwrap(), 0, "{args:?}");
        }
        assert!(LLM.contains("imagenext-watch"));
    }

    #[test]
    fn gen_writes_files_into_a_directory() {
        let site = Site::new("");
        let dir = site.dir.path().join("out");
        let d = dir.to_str().unwrap();
        assert_eq!(
            run(&cli(&site, &["gen", "nginx", "--split", "--out", d]), &quiet()).unwrap(),
            0
        );
        assert!(dir.join("imagenext-map.conf").exists());
        assert!(dir.join("imagenext-location.conf").exists());
        assert_eq!(run(&cli(&site, &["gen", "nginx", "--out", d]), &quiet()).unwrap(), 0);
        assert!(dir.join("imagenext.conf").exists());
        // A file where the directory should be.
        let f = site.dir.path().join("file");
        std::fs::write(&f, "").unwrap();
        let e = run(&cli(&site, &["gen", "iis", "--out", f.to_str().unwrap()]), &quiet())
            .err()
            .unwrap();
        assert_eq!(e.code, exit::RUNTIME);
    }

    #[cfg(unix)]
    #[test]
    fn gen_systemd_checks_the_user() {
        let site = Site::new("");
        let e = run(
            &cli(&site, &["gen", "systemd", "--user", "imagenext-no-such-user"]),
            &quiet(),
        )
        .err()
        .unwrap();
        assert_eq!(e.code, exit::CONFIG);
        assert!(
            e.message.contains("imagenext-no-such-user cannot run the service"),
            "{}",
            e.message
        );
        let me = imagenext_cli::access::Account::current().name;
        assert_eq!(
            run(&cli(&site, &["gen", "systemd", "--user", &me]), &quiet()).unwrap(),
            0
        );
    }

    #[test]
    fn check_and_prepare() {
        let site = Site::new("");
        let code = run(&cli(&site, &["check"]), &quiet()).unwrap();
        assert!(code == exit::OK || code == exit::CONFIG, "{code}");
        if !imagenext_core::perms::is_root() {
            assert_eq!(run(&cli(&site, &["prepare"]), &quiet()).unwrap(), 0);
            let c = site.config();
            assert!(c.state_dir.is_dir() && c.cache_dir.is_dir());
        }
    }

    #[test]
    fn configuration_errors() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("watch.toml");
        let c = Cli::try_parse_from(["imagenext-watch", "--config", missing.to_str().unwrap(), "status"]).unwrap();
        let e = run(&c, &quiet()).err().unwrap();
        assert_eq!(e.code, exit::CONFIG);
        assert!(e.message.contains("always reads one"), "{}", e.message);
        std::fs::write(&missing, "root = \"/r\"\nnot_a_key = 1\n").unwrap();
        assert_eq!(run(&c, &quiet()).err().unwrap().code, exit::CONFIG);
        if !cfg!(windows) {
            let site = Site::new("");
            let e = run(&cli(&site, &["service", "run"]), &quiet()).err().unwrap();
            assert_eq!(e.code, exit::CONFIG);
        }
    }

    #[test]
    fn prepare_user_prefers_the_option() {
        assert_eq!(prepare_user(Some("web"), &Platform::current()).as_deref(), Some("web"));
    }
}
