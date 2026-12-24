//! imagenext-batch: converts a site's images to WebP / AVIF in one run and
//! prints the web server rules that serve them. One-shot only (cron, deploy
//! hooks, a CGI you write, the PHP package's bundled converter).
//! Manual: docs/en/batch/.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand};
use imagenext_cli::load::{self, Failure, Loaded, RootArgs};
use imagenext_cli::{check, explain, fmt, gen, lastrun, reset, status, system, token, version, Out, Program};
use imagenext_core::log::{events, LogLevel, Sink};
use imagenext_core::{exit, perms, prepare, Config, Error, Event, Logger, Platform, RelPath};
use imagenext_worker::{Converted, RunOptions, Worker};
use serde_json::json;

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(windows)]
const CONFIG_HELP: &str =
    "The configuration file (default: IMAGENEXT_CONFIG, then %ProgramData%\\imagenext\\batch.toml)";
#[cfg(target_os = "freebsd")]
const CONFIG_HELP: &str =
    "The configuration file (default: IMAGENEXT_CONFIG, then /usr/local/etc/imagenext/batch.toml)";
#[cfg(target_os = "macos")]
const CONFIG_HELP: &str =
    "The configuration file (default: IMAGENEXT_CONFIG, then $(brew --prefix)/etc/imagenext/batch.toml)";
#[cfg(not(any(windows, target_os = "freebsd", target_os = "macos")))]
const CONFIG_HELP: &str = "The configuration file (default: IMAGENEXT_CONFIG, then /etc/imagenext/batch.toml)";

#[cfg(windows)]
const STATE_HELP: &str =
    "With --root: state_dir, the records and locks (default %ProgramData%\\imagenext\\<site>\\state)";
#[cfg(target_os = "freebsd")]
const STATE_HELP: &str = "With --root: state_dir, the records and locks (default /var/db/imagenext/<site>/state)";
#[cfg(target_os = "macos")]
const STATE_HELP: &str =
    "With --root: state_dir, the records and locks (default $(brew --prefix)/var/imagenext/<site>/state)";
#[cfg(not(any(windows, target_os = "freebsd", target_os = "macos")))]
const STATE_HELP: &str = "With --root: state_dir, the records and locks (default /var/lib/imagenext/<site>/state)";
const LLM: &str = include_str!("llm.md");

#[derive(Parser)]
#[command(
    name = "imagenext-batch",
    version = VERSION,
    about = "Convert a site's images to WebP / AVIF and print the web server rules that serve them.",
    after_help = "Manual: https://imagenext.net/en/batch/ · exit codes: 0 ok, 1 runtime error, 2 usage or configuration, \
                  3 locked, 4 stopped at --max-time, 5 reset changed nothing"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
    #[arg(long, global = true, value_name = "PATH", help = CONFIG_HELP)]
    config: Option<PathBuf>,
    /// Use this document root and default settings instead of a file.
    #[arg(long, global = true, value_name = "DIR")]
    root: Option<PathBuf>,
    /// With --root: cache_dir, the variants (default <root>/imagenext).
    #[arg(long, global = true, value_name = "DIR")]
    cache: Option<PathBuf>,
    #[arg(long, global = true, value_name = "DIR", help = STATE_HELP)]
    state: Option<PathBuf>,
    /// Machine-readable output.
    #[arg(long, global = true)]
    json: bool,
    /// Print only errors on the terminal (a log.file keeps its level).
    #[arg(long, short, global = true)]
    quiet: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Convert every original that needs it, then remove variants of originals that are gone.
    Run {
        /// Stop starting conversions after this long (50s, 10m; a bare number is seconds). Exit code 4.
        #[arg(long, value_name = "DURATION")]
        max_time: Option<String>,
        /// Images converted in parallel (overrides jobs).
        #[arg(long)]
        jobs: Option<usize>,
        /// Run as root: the user the site's state directory and cache_dir are handed to (default: the web server's user).
        #[arg(long)]
        user: Option<String>,
    },
    /// Convert specific originals (paths relative to root, or absolute inside it).
    Convert {
        #[arg(required_unless_present = "stdin", conflicts_with = "stdin", value_name = "PATH")]
        paths: Vec<String>,
        /// Read the paths from standard input, one per line, instead of the command line
        /// (imagenext-php: a path from a request never reaches a command line).
        #[arg(long)]
        stdin: bool,
        /// Images converted in parallel (overrides jobs).
        #[arg(long)]
        jobs: Option<usize>,
        /// Convert even if the variants are fresh.
        #[arg(long)]
        force: bool,
        /// Run as root: the user the site's state directory and cache_dir are handed to.
        #[arg(long)]
        user: Option<String>,
    },
    /// Show the decision for a request, e.g. explain /img/a.jpg --accept image/webp.
    Explain {
        #[arg(value_name = "URL-PATH")]
        url: String,
        /// The Accept header to decide for.
        #[arg(long)]
        accept: Option<String>,
    },
    /// Counts, savings, unconverted images, free space, whether a reset is needed.
    Status,
    /// Validate the configuration, file systems, permissions and records.
    Check {
        /// Also check that this user (the web server's) can read the variants.
        #[arg(long, value_name = "USER")]
        web_user: Option<String>,
    },
    /// Remove all variants, marks and records (shows the plan, asks, checks).
    Reset {
        /// Do not ask; the changes are still shown and checked.
        #[arg(long)]
        yes: bool,
        /// Show the changes and run the checks; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Print a configuration snippet: nginx, htaccess, iis, systemd, admin-token.
    Gen {
        #[arg(value_parser = ["nginx", "htaccess", "iis", "systemd", "admin-token"])]
        target: String,
        /// nginx: a map for http { } and a location file for server { }.
        #[arg(long)]
        split: bool,
        /// nginx: write the files into this directory; systemd: write the service and the timer.
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
        /// htaccess: the URL prefix of the root, e.g. /blog/.
        #[arg(long, value_name = "PREFIX")]
        base: Option<String>,
        /// systemd: the unit's User / Group (default: the web server's user).
        #[arg(long)]
        user: Option<String>,
        /// systemd: print the timer instead of the service.
        #[arg(long)]
        timer: bool,
    },
    /// The package version, the core and cache layout it uses, and the bundled encoders.
    Version,
    /// A reference written for AI agents (commands, files, pitfalls).
    Llm,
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

fn load(cli: &Cli, platform: &Platform) -> Result<Loaded, Failure> {
    let root = match &cli.root {
        Some(r) => Some(RootArgs {
            root: r.clone(),
            cache: cli.cache.clone(),
            state: cli.state.clone(),
        }),
        None => {
            if cli.cache.is_some() || cli.state.is_some() {
                return Err(Failure::new(exit::CONFIG, "--cache and --state need --root"));
            }
            None
        }
    };
    load::batch(cli.config.as_deref(), root, platform)
}

/// `--quiet` quiets the terminal only: a `log.file` keeps its `log.level`.
fn logger(cfg: &Config, out: &Out) -> Logger {
    let mut c = cfg.clone();
    if out.quiet && c.log.file.is_none() && c.log.level != LogLevel::Error {
        c.log.level = LogLevel::Error;
    }
    Logger::from_config("batch", &c, Sink::Stderr)
}

/// As root: create the site's state directory and `cache_dir` and hand them
/// to the web server's user (or `--user`), as the packages' services do.
/// Returns that user: after the run, what root wrote is handed over too
/// ([`adopt_after_root_run`]), so the user's own runs (cron) can go on.
fn prepare_as_root(l: &Loaded, user: Option<&str>, platform: &Platform) -> Result<Option<String>, Failure> {
    if !perms::is_root() {
        return Ok(None);
    }
    let user = match user {
        Some(u) => Some(u.to_string()),
        None => {
            let u = load::default_web_user(platform);
            load::user_exists(&u).then_some(u)
        }
    };
    prepare::prepare_site(&l.config, platform, user.as_deref(), false)?;
    Ok(user)
}

/// After a run as root: hands the variants, marks, records and locks root
/// wrote to the user `prepare_as_root` chose.
fn adopt_after_root_run(l: &Loaded, user: Option<&str>, out: &Out) {
    if let Some(u) = user {
        if let Err(e) = prepare::adopt_after_root_run(&l.config, u) {
            out.warn(format!("could not hand the cache and state directories to {u}: {e}"));
        }
    }
}

fn open_worker(l: &Loaded, log: &Logger) -> Result<Worker, Failure> {
    Worker::open_with_log(l.config.clone(), log.clone()).map_err(|e| match e {
        Error::Io { ref source, .. } if source.kind() == std::io::ErrorKind::PermissionDenied => Failure::new(
            exit::RUNTIME,
            format!(
                "{e}\n  run it as the user that converts (the web server's: {}), or once as root ({}), which hands the \
                 directories to that user; `imagenext-batch check` shows what is wrong",
                check::as_user(&load::default_web_user(&Platform::current()), "imagenext-batch …"),
                check::as_root("imagenext-batch run")
            ),
        ),
        e => e.into(),
    })
}

fn run(cli: &Cli, out: &Out) -> Result<i32, Failure> {
    let platform = Platform::current();
    match &cli.command {
        Command::Version => Ok(version::print(out, Program::Batch, VERSION)),
        Command::Llm => {
            print!("{LLM}");
            Ok(0)
        }
        Command::Gen {
            target,
            split,
            out: dir,
            base,
            user,
            timer,
        } => {
            if target == "admin-token" {
                return Ok(gen_admin_token(out));
            }
            let l = load(cli, &platform)?;
            gen_rules(
                out,
                &l,
                target,
                *split,
                dir.as_deref(),
                base.as_deref(),
                user.as_deref(),
                *timer,
                &platform,
            )
        }
        Command::Run { max_time, jobs, user } => {
            let mut l = load(cli, &platform)?;
            let handed_to = prepare_as_root(&l, user.as_deref(), &platform)?;
            l.choose_state(&platform)?;
            if let Some(j) = jobs {
                l.config.jobs = (*j).max(1);
            }
            let max = match max_time {
                Some(t) => Some(
                    imagenext_core::duration::parse(t)
                        .map_err(|e| Failure::new(exit::CONFIG, format!("--max-time: {e}")))?
                        .as_duration(),
                ),
                None => None,
            };
            let log = logger(&l.config, out);
            let w = open_worker(&l, &log)?;
            let started = Instant::now();
            let result = w.batch(RunOptions {
                max_duration: max,
                trigger: "run",
            });
            log.flush(true);
            let stale = w.stale_reason();
            drop(w);
            let s = match result {
                Ok(s) => s,
                Err(e @ Error::Locked { .. }) => {
                    return Err(Failure::new(
                        e.exit_code(),
                        format!("{e}: another run or imagenext-watch is working on this site; nothing to do now"),
                    ))
                }
                Err(e) => {
                    adopt_after_root_run(&l, handed_to.as_deref(), out);
                    return Err(e.into());
                }
            };
            let took = started.elapsed();
            lastrun::write(&l.config, "imagenext-batch", "run", &s, took);
            adopt_after_root_run(&l, handed_to.as_deref(), out);
            let code = if !s.errors.is_empty() {
                exit::RUNTIME
            } else {
                s.exit_code()
            };
            out.json(&json!({
                "converted": s.converted, "fresh": s.fresh, "adopted": s.adopted, "rejected": s.rejected,
                "unsupported": s.unsupported, "failed": s.failed, "pruned": s.pruned,
                "bytes_before": s.bytes_before, "bytes_after": s.bytes_after,
                "incomplete": s.incomplete, "disk_low": s.disk_low, "errors": s.errors,
                "ms": took.as_millis() as u64, "exit_code": code,
                "stale": stale,
            }));
            out.line(format!(
                "converted {} originals in {}{}",
                fmt::count(s.converted),
                fmt::duration(took),
                if s.fresh > 0 {
                    format!(" ({} up to date)", fmt::count(s.fresh))
                } else {
                    String::new()
                }
            ));
            if s.converted > 0 {
                out.line(format!(
                    "  adopted {}   rejected {}   unsupported {}   failed {}",
                    fmt::count(s.adopted),
                    fmt::count(s.rejected),
                    fmt::count(s.unsupported),
                    fmt::count(s.failed)
                ));
                out.line(format!("  {}", fmt::saving(s.bytes_before, s.bytes_after)));
            }
            if s.pruned > 0 {
                out.line(format!(
                    "  pruned {} records of removed originals",
                    fmt::count(s.pruned)
                ));
            }
            if s.incomplete {
                out.line("stopped at --max-time: run again to continue (exit code 4)");
            }
            if s.disk_low {
                out.warn(format!(
                    "stopped: free space is below min_free ({}); originals are served until space is freed",
                    l.config.min_free
                ));
            }
            if let Some(why) = stale {
                out.warn(why);
            }
            for e in &s.errors {
                eprintln!("error: {e}");
            }
            Ok(code)
        }
        Command::Convert {
            paths,
            stdin,
            jobs,
            force,
            user,
        } => {
            let mut l = load(cli, &platform)?;
            let handed_to = prepare_as_root(&l, user.as_deref(), &platform)?;
            l.choose_state(&platform)?;
            if let Some(j) = jobs {
                l.config.jobs = (*j).max(1);
            }
            let log = logger(&l.config, out);
            let w = open_worker(&l, &log)?;
            let mut code = exit::OK;
            let mut results = Vec::new();
            let paths = if *stdin {
                read_paths(std::io::stdin().lock())?
            } else {
                paths.clone()
            };
            for p in &paths {
                let rel = match resolve(&l.config, p) {
                    Ok(r) => r,
                    Err(e) => {
                        eprintln!("error: {p}: {e}");
                        results.push(json!({"path": p, "result": "invalid", "error": e}));
                        code = code.max(exit::CONFIG);
                        continue;
                    }
                };
                if *force {
                    forget(&w, &rel);
                }
                let r = w.convert_now(&rel);
                let (word, detail) = match &r {
                    Ok(Converted::Done(rec)) => {
                        let mut parts = Vec::new();
                        for f in l.config.wanted_formats() {
                            if let Some(o) = rec.outcome(*f) {
                                parts.push(format!(
                                    "{} {}",
                                    f.extension(),
                                    outcome_text(rec, *f, o, l.config.min_saving)
                                ));
                            }
                        }
                        ("converted", parts.join(", "))
                    }
                    Ok(Converted::Fresh) => ("fresh", "up to date".into()),
                    Ok(Converted::Busy) => ("busy", "every conversion slot is busy; converted later".into()),
                    Ok(Converted::AlreadyConverting) => ("converting", "another process is converting it".into()),
                    Ok(Converted::DiskLow) => ("disk_low", "free space is below min_free".into()),
                    Ok(Converted::OutOfScope) => (
                        "out_of_scope",
                        "not converted (excluded, hidden, or not an image extension)".into(),
                    ),
                    Ok(Converted::Missing) => (
                        "missing",
                        "the original does not exist (its variants were removed)".into(),
                    ),
                    Ok(Converted::ChangedDuringConversion) => {
                        ("changed", "the original changed while it was converted".into())
                    }
                    Err(e) => {
                        code = code.max(e.exit_code());
                        ("error", e.to_string())
                    }
                };
                results.push(json!({"path": rel.as_str(), "result": word, "detail": detail}));
                out.line(format!("{}: {detail}", rel.as_str()));
            }
            // imagenext-php starts `convert --stdin` after a response: when a deploy rewrote this original
            // without changing it, re-stamp the whole site now (as the modules' converter does), not one
            // request at a time.
            if *stdin && w.met_rewritten() {
                if let Err(e) = w.restamp_sweep() {
                    log.emit(Event::error(e.event().unwrap_or(events::FS_ERROR)).err(&e));
                }
            }
            log.flush(true);
            drop(w);
            adopt_after_root_run(&l, handed_to.as_deref(), out);
            out.json(&json!({"results": results, "exit_code": code}));
            Ok(code)
        }
        Command::Explain { url, accept } => {
            let mut l = load(cli, &platform)?;
            l.plan_state(&platform);
            Ok(explain::run(out, &l.config, url, accept.as_deref()))
        }
        Command::Status => {
            let mut l = load(cli, &platform)?;
            l.plan_state(&platform);
            Ok(status::run(out, Program::Batch, &l.config))
        }
        Command::Check { web_user } => {
            let mut l = load(cli, &platform)?;
            l.plan_state(&platform);
            if !out.json && !out.quiet {
                println!("Checking {}:", l.describe());
            }
            let items = check::common(Program::Batch, &l, web_user.as_deref());
            Ok(check::report(out, &items))
        }
        Command::Reset { yes, dry_run } => {
            let mut l = load(cli, &platform)?;
            l.plan_state(&platform);
            let log = logger(&l.config, out);
            let code = reset::run(
                out,
                system::Options {
                    yes: *yes,
                    dry_run: *dry_run,
                },
                &l.config,
                &log,
            );
            log.flush(true);
            Ok(code)
        }
    }
}

/// One format's outcome for `convert`. A rejected variant that was smaller
/// than the original enough but larger than the other, adopted one
/// (`policy = "smallest"`) says so.
fn outcome_text(
    rec: &imagenext_core::Record,
    f: imagenext_core::Format,
    o: &imagenext_core::Outcome,
    min_saving: f64,
) -> String {
    use imagenext_core::Outcome::*;
    let before = rec.source.size;
    match o {
        Adopted { size } => format!(
            "adopted {} → {} ({})",
            fmt::count(before),
            fmt::count(*size),
            fmt::change(before, *size)
        ),
        Rejected { size } => {
            let other = match f {
                imagenext_core::Format::Webp => imagenext_core::Format::Avif,
                imagenext_core::Format::Avif => imagenext_core::Format::Webp,
            };
            let saved_enough = (*size as f64) <= before as f64 * (1.0 - min_saving);
            let why = match rec.outcome(other).and_then(imagenext_core::Outcome::adopted_size) {
                Some(kept) if saved_enough && kept <= *size => format!("larger than the {}", other.extension()),
                _ => "not smaller enough".to_string(),
            };
            format!("rejected ({} → {}, {why})", fmt::count(before), fmt::count(*size))
        }
        Unsupported { reason } => format!("unsupported ({reason})"),
        Failed { reason } => format!("failed ({reason})"),
    }
}

/// A path relative to the root, or absolute inside it (also a URL-like
/// `/img/a.jpg` when that is not a file system path).
/** At most this much of standard input is read for `convert --stdin` (imagenext-php sends one path). */
const STDIN_LIMIT: u64 = 1 << 20;

/// The paths of `convert --stdin`: one per line (LF or CRLF), empty lines skipped.
fn read_paths(r: impl std::io::Read) -> Result<Vec<String>, Failure> {
    let mut buf = Vec::new();
    r.take(STDIN_LIMIT + 1)
        .read_to_end(&mut buf)
        .map_err(|e| Failure::new(exit::RUNTIME, format!("reading standard input: {e}")))?;
    if buf.len() as u64 > STDIN_LIMIT {
        return Err(Failure::new(
            exit::CONFIG,
            format!("standard input is larger than {STDIN_LIMIT} bytes"),
        ));
    }
    let text = String::from_utf8(buf).map_err(|_| Failure::new(exit::CONFIG, "standard input is not UTF-8"))?;
    Ok(text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

fn resolve(c: &Config, p: &str) -> Result<RelPath, String> {
    let path = Path::new(p);
    // `/img/a.jpg` is not absolute on Windows (no drive), but it is never a path relative to the root either.
    if path.is_absolute() || p.starts_with('/') {
        let canon_root = c.root.canonicalize().unwrap_or_else(|_| c.root.clone());
        for root in [&c.root, &canon_root] {
            if let Ok(r) = RelPath::from_file(root, path) {
                return Ok(r);
            }
        }
        if let Ok(canon) = path.canonicalize() {
            if let Ok(r) = RelPath::from_file(&canon_root, &canon) {
                return Ok(r);
            }
        }
        if !path.exists() {
            if let Ok(r) = RelPath::from_url_path(&p.replace('\\', "/")) {
                if r.source_path(&c.root).exists() {
                    return Ok(r);
                }
            }
        }
        return Err(format!("not inside root {}", c.root.display()));
    }
    RelPath::parse(&p.replace('\\', "/")).map_err(|e| format!("{e:?}"))
}

/// `--force`: forget the variants, marks and record so the original is converted again.
fn forget(w: &Worker, rel: &RelPath) {
    let cache = &w.config().cache_dir;
    for f in [imagenext_core::Format::Webp, imagenext_core::Format::Avif] {
        let _ = perms::remove_file(&rel.mark_path(cache, f));
        // Keep the variant in place (it is replaced atomically) but make it look old.
        let v = rel.variant_path(cache, f);
        if v.exists() {
            if let Ok(file) = std::fs::File::options().write(true).open(&v) {
                let _ = file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1));
            }
        }
    }
    if let Some(m) = w.meta() {
        let _ = m.delete(rel);
    }
}

fn gen_admin_token(out: &Out) -> i32 {
    match token::new_token() {
        Ok((t, h)) => {
            out.json(&json!({"token": t, "sha256": h, "config_php": token::config_php_line(&h)}));
            if !out.json {
                println!("token:      {t}");
                println!("config.php: {}", token::config_php_line(&h));
                if !out.quiet {
                    eprintln!();
                    eprintln!("Keep the token: you enter it on the setup and status pages. Only its hash goes into");
                    eprintln!("imagenext/config.php; the token cannot be recovered from it.");
                }
            }
            0
        }
        Err(e) => out.fail(exit::RUNTIME, e),
    }
}

#[allow(clippy::too_many_arguments)]
fn gen_rules(
    out: &Out,
    l: &Loaded,
    target: &str,
    split: bool,
    dir: Option<&Path>,
    base: Option<&str>,
    user: Option<&str>,
    timer: bool,
    platform: &Platform,
) -> Result<i32, Failure> {
    let c = &l.config;
    let write = |dir: &Path, name: &str, text: &str| -> Result<PathBuf, Failure> {
        std::fs::create_dir_all(dir).map_err(|e| Failure::new(exit::RUNTIME, format!("{}: {e}", dir.display())))?;
        let p = dir.join(name);
        std::fs::write(&p, text).map_err(|e| Failure::new(exit::RUNTIME, format!("{}: {e}", p.display())))?;
        Ok(p)
    };
    let emit = |files: Vec<(&str, String)>| -> Result<i32, Failure> {
        match dir {
            Some(d) => {
                let mut written = Vec::new();
                for (name, text) in &files {
                    written.push(write(d, name, text)?);
                }
                out.json(&json!({"written": written}));
                for p in written {
                    out.line(format!("wrote {}", p.display()));
                }
            }
            None => {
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
            }
        }
        Ok(0)
    };
    match target {
        "nginx" => {
            let n = gen::nginx(Program::Batch, c, split);
            match n.map {
                Some(m) => emit(vec![("imagenext-map.conf", m), ("imagenext-location.conf", n.server)]),
                None => emit(vec![("imagenext.conf", n.server)]),
            }
        }
        "htaccess" => {
            let h = gen::htaccess(Program::Batch, c, base).map_err(|e| Failure::new(exit::CONFIG, e))?;
            emit(vec![(".htaccess.imagenext", h)])
        }
        "iis" => {
            let s = gen::iis(Program::Batch, c).map_err(|e| Failure::new(exit::CONFIG, e))?;
            emit(vec![("web.config.imagenext", s)])
        }
        "systemd" => {
            if timer && dir.is_none() {
                // The timer alone runs no command as anyone: nothing to check.
                return emit(vec![("imagenext-batch.timer", gen::batch_timer())]);
            }
            let user = user
                .map(String::from)
                .unwrap_or_else(|| load::default_web_user(platform));
            let problems = unit_user_problems(c, &user);
            if !problems.is_empty() {
                let mut msg = format!("{user} cannot run this unit:");
                for p in &problems {
                    msg.push_str(&format!("\n  {p}"));
                }
                msg.push_str("\n  choose another user with --user, or fix the permissions (imagenext-batch check --web-user ...)");
                return Err(Failure::new(exit::CONFIG, msg));
            }
            let exe = std::env::current_exe()
                .ok()
                .and_then(|p| p.canonicalize().ok())
                .unwrap_or_else(|| PathBuf::from("/usr/bin/imagenext-batch"));
            let u = gen::UnitArgs {
                exe,
                config_args: l.args(),
                group: imagenext_cli::access::primary_group(&user),
                user,
            };
            let site_state = platform.site_dir(&c.site).join("state");
            let state_directory = (c.state_dir == site_state)
                .then(|| {
                    c.state_dir
                        .strip_prefix("/var/lib")
                        .ok()
                        .map(|p| p.display().to_string())
                })
                .flatten();
            let service = gen::batch_service(&u, state_directory.as_deref());
            if dir.is_some() {
                emit(vec![
                    ("imagenext-batch.service", service),
                    ("imagenext-batch.timer", gen::batch_timer()),
                ])
            } else {
                emit(vec![("imagenext-batch.service", service)])
            }
        }
        _ => Err(Failure::new(exit::CONFIG, format!("unknown target {target}"))),
    }
}

/// The checks of `check --web-user` for a unit's user: it exists, can read
/// the root and write (or create) the cache.
fn unit_user_problems(c: &Config, user: &str) -> Vec<String> {
    use imagenext_cli::access::{can, Account, Want};
    let a = match Account::lookup(user) {
        Ok(a) => a,
        Err(e) => return vec![e],
    };
    let mut v = Vec::new();
    if let Err(e) = can(&a, &c.root, Want::Read) {
        v.push(e);
    }
    if let Err(e) = can(&a, &c.cache_dir, Want::Write) {
        v.push(e);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use imagenext_core::{FileStat, Format, Outcome, Record};

    fn rec(webp: Option<Outcome>, avif: Option<Outcome>) -> Record {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a");
        std::fs::write(&p, vec![0u8; 1000]).unwrap();
        Record {
            source: FileStat::of(&p).unwrap(),
            webp,
            avif,
            converted_at: 0,
            notes: vec![],
            digest: None,
        }
    }

    #[test]
    fn convert_says_why_a_variant_was_rejected() {
        let r = rec(
            Some(Outcome::Adopted { size: 400 }),
            Some(Outcome::Rejected { size: 500 }),
        );
        assert_eq!(
            outcome_text(&r, Format::Avif, r.avif.as_ref().unwrap(), 0.1),
            "rejected (1,000 → 500, larger than the webp)"
        );
        assert!(outcome_text(&r, Format::Webp, r.webp.as_ref().unwrap(), 0.1).starts_with("adopted 1,000 → 400 ("));
        // Not smaller enough than the original, whatever the other format did.
        let r = rec(
            Some(Outcome::Adopted { size: 400 }),
            Some(Outcome::Rejected { size: 950 }),
        );
        assert_eq!(
            outcome_text(&r, Format::Avif, r.avif.as_ref().unwrap(), 0.1),
            "rejected (1,000 → 950, not smaller enough)"
        );
        let u = Outcome::Unsupported { reason: "cmyk".into() };
        assert_eq!(outcome_text(&r, Format::Webp, &u, 0.1), "unsupported (cmyk)");
        let f = Outcome::Failed { reason: "boom".into() };
        assert_eq!(outcome_text(&r, Format::Webp, &f, 0.1), "failed (boom)");
    }

    #[test]
    fn convert_stdin_reads_one_path_per_line() {
        let got = read_paths(&b"img/a.jpg\r\n\nimg/b c.png\n'; rm -rf /\n"[..]).unwrap();
        assert_eq!(got, ["img/a.jpg", "img/b c.png", "'; rm -rf /"]);
        assert!(read_paths(&b""[..]).unwrap().is_empty());
        assert_eq!(read_paths(&b"\xff"[..]).unwrap_err().code, exit::CONFIG);
        assert_eq!(
            read_paths(&vec![b'a'; STDIN_LIMIT as usize + 1][..]).unwrap_err().code,
            exit::CONFIG
        );
    }

    #[test]
    fn resolve_paths_relative_absolute_and_url_like() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("html");
        std::fs::create_dir_all(root.join("img")).unwrap();
        std::fs::write(root.join("img/a.jpg"), b"x").unwrap();
        let c = Config::from_root(&root, None, Some(&dir.path().join("state"))).unwrap();
        assert_eq!(resolve(&c, "img/a.jpg").unwrap().as_str(), "img/a.jpg");
        assert_eq!(resolve(&c, "img\\a.jpg").unwrap().as_str(), "img/a.jpg");
        let abs = root.join("img/a.jpg");
        assert_eq!(resolve(&c, abs.to_str().unwrap()).unwrap().as_str(), "img/a.jpg");
        if cfg!(unix) {
            assert_eq!(resolve(&c, "/img/a.jpg").unwrap().as_str(), "img/a.jpg");
            assert!(resolve(&c, "/img/none.jpg").unwrap_err().contains("not inside root"));
        }
        assert!(resolve(&c, "../x.jpg").is_err());
    }
}
