//! `imagenext-convert`: the converter bundled with the Apache and nginx modules.
//!
//! ```text
//! imagenext-convert --config <state_dir>/effective.toml [--] <original>...
//! imagenext-convert --config <state_dir>/effective.toml --reset-if-stale
//! imagenext-convert version
//! ```
//!
//! The contract with the modules (keep it stable; both modules depend on it):
//!
//! * The module writes `<state_dir>/effective.toml` (any form's file is read; the
//!   modules write `form = "apache"` / `"nginx"`), then starts this program after a
//!   response, detached (double fork, `setsid`), with stdin and stdout on
//!   `/dev/null` and stderr on the web server's error log.
//! * Each `<original>` is an absolute path under `root` (Apache `r->filename`,
//!   nginx `$request_filename`) or a path relative to `root` (`img/a.jpg`).
//! * Each is converted within the `jobs` slots (`Worker::convert_now`): when every
//!   slot is busy or the image is already being converted, nothing is done. The
//!   program lowers its priority (`nice 10`) and exits when done.
//! * When the cache was built with other conversion settings (`config.stale`), it
//!   resets the cache (variants, marks, settings, records) and converts again.
//! * `--reset-if-stale` with no original: only that check and reset (a module's
//!   master runs it as the web server's user at start-up and on reloads, since a
//!   changed quality alone leaves every variant looking current to the decision).
//! * Logs go to stderr (or `log.file`) in the shared format, `form` = the form
//!   named in the file.
//!
//! Exit codes: `0` done (also when busy, fresh, or free space is low), `1` runtime
//! error, `2` configuration or state problem (`state.mismatch`, `cache.layout`, bad
//! file), `3` the cache had to be reset but a run holds `worker.lock`, `64` usage.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use imagenext_core::log::{events, Event, Logger, Sink};
use imagenext_core::{effective, exit, settings, Config, Error, RelPath, CORE_VERSION};
use imagenext_worker::{reset, Converted, Worker};

const USAGE: &str = "\
imagenext-convert: the converter bundled with the image/next Apache and nginx modules.

Usage:
  imagenext-convert --config <state_dir>/effective.toml [--] <original>...
  imagenext-convert --config <state_dir>/effective.toml --reset-if-stale
  imagenext-convert version

Converts each original (an absolute path under `root`, or a path relative to it)
within the `jobs` slots and exits. The modules start it after a response; you do
not need to run it yourself (use `imagenext-batch run --config <same file>` to
convert a whole site).
";

const USAGE_EXIT: u8 = 64;

/// What the command line asks for.
#[derive(Debug, PartialEq)]
enum Cmd {
    Version,
    Help,
    /// Convert `paths` (none with `--reset-if-stale`: only that check).
    Convert {
        config: PathBuf,
        paths: Vec<PathBuf>,
    },
}

fn parse_args(args: impl IntoIterator<Item = std::ffi::OsString>) -> Result<Cmd, String> {
    let mut args = args.into_iter();
    let mut config: Option<PathBuf> = None;
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut rest = false;
    let mut reset_only = false;
    while let Some(a) = args.next() {
        if rest {
            paths.push(a.into());
            continue;
        }
        match a.to_str() {
            Some("--") => rest = true,
            Some("--reset-if-stale") => reset_only = true,
            Some("--config") | Some("-c") => match args.next() {
                Some(v) => config = Some(v.into()),
                None => return Err("--config needs a path".into()),
            },
            Some(s) if s.starts_with("--config=") => config = Some(PathBuf::from(&s["--config=".len()..])),
            Some("version") | Some("--version") | Some("-V") if paths.is_empty() => return Ok(Cmd::Version),
            Some("--help") | Some("-h") | Some("help") if paths.is_empty() => return Ok(Cmd::Help),
            Some(s) if s.starts_with('-') && s.len() > 1 => return Err(format!("unknown option {s}")),
            _ => paths.push(a.into()),
        }
    }
    let Some(config) = config else {
        return Err("--config <state_dir>/effective.toml is required".into());
    };
    if paths.is_empty() && !reset_only {
        return Err("no original given".into());
    }
    Ok(Cmd::Convert { config, paths })
}

fn main() -> ExitCode {
    match parse_args(std::env::args_os().skip(1)) {
        Ok(Cmd::Version) => {
            println!(
                "imagenext-convert {} (core {CORE_VERSION}, cache layout {})",
                env!("CARGO_PKG_VERSION"),
                settings::LAYOUT_VERSION
            );
            ExitCode::SUCCESS
        }
        Ok(Cmd::Help) => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        Ok(Cmd::Convert { config, paths }) => {
            lower_priority();
            ExitCode::from(run(&config, &paths) as u8)
        }
        Err(msg) => usage(&msg),
    }
}

fn usage(msg: &str) -> ExitCode {
    eprintln!("imagenext-convert: {msg}\n\n{USAGE}");
    ExitCode::from(USAGE_EXIT)
}

#[cfg(unix)]
fn lower_priority() {
    // nice 10 relative to the web server, at most 10 in all.
    // SAFETY: plain syscalls on this process.
    unsafe {
        *libc_errno() = 0;
        let now = libc::getpriority(libc::PRIO_PROCESS, 0);
        if now < 10 {
            libc::setpriority(libc::PRIO_PROCESS, 0, 10);
        }
    }
}

#[cfg(all(unix, any(target_os = "linux", target_os = "android")))]
unsafe fn libc_errno() -> *mut libc::c_int {
    libc::__errno_location()
}
#[cfg(all(unix, any(target_os = "freebsd", target_os = "macos")))]
unsafe fn libc_errno() -> *mut libc::c_int {
    libc::__error()
}

#[cfg(not(unix))]
fn lower_priority() {}

fn run(config_path: &Path, paths: &[PathBuf]) -> i32 {
    let cfg = match effective::read(config_path) {
        Ok(c) => c,
        Err(e) => {
            // No settings yet: log in the default format to stderr.
            let log = Logger::new(
                "convert",
                imagenext_core::log::LogLevel::Info,
                Default::default(),
                Sink::Stderr,
            );
            log.emit(
                Event::error(e.event().unwrap_or(events::CONVERT_FAILED))
                    .err(&e)
                    .text(format!("imagenext-convert cannot read {}: {e}", config_path.display())),
            );
            return e.exit_code();
        }
    };
    let log = Logger::from_config(cfg.form.name(), &cfg, Sink::Stderr);
    let code = convert_all(&cfg, &log, paths);
    log.flush(true);
    code
}

fn open(cfg: &Config, log: &Logger) -> Result<Worker, i32> {
    // This program resets a stale cache itself: config.stale must not ask the reader to.
    let w = Worker::open_rebuilding(cfg.clone(), log.clone()).map_err(|e| fail(log, &e))?;
    if w.stale_reason().is_none() {
        return Ok(w);
    }
    // `config.stale` was logged by the worker: rebuild the cache with these settings.
    drop(w);
    match reset(cfg, log) {
        Ok(_) => {}
        // A run or imagenext-watch is working on this site; it will reset or convert.
        Err(Error::Locked { .. }) => return Err(exit::LOCKED),
        Err(e) => return Err(fail(log, &e)),
    }
    Worker::open_with_log(cfg.clone(), log.clone()).map_err(|e| fail(log, &e))
}

/// Logs an error the worker did not log itself, and gives its exit code.
fn fail(log: &Logger, e: &Error) -> i32 {
    match e {
        // Logged by Worker::open_with_log.
        Error::StateMismatch { .. } | Error::CacheLayout { .. } => {}
        _ => log.emit(Event::error(e.event().unwrap_or(events::FS_ERROR)).err(e)),
    }
    e.exit_code()
}

fn convert_all(cfg: &Config, log: &Logger, paths: &[PathBuf]) -> i32 {
    let w = match open(cfg, log) {
        Ok(w) => w,
        Err(code) => return code,
    };
    let mut code = exit::OK;
    for p in paths {
        let rel = if p.is_absolute() {
            RelPath::from_file(&cfg.root, p)
        } else {
            p.to_str()
                .ok_or(imagenext_core::PathError::Encoding)
                .and_then(RelPath::parse)
        };
        let rel = match rel {
            Ok(r) => r,
            Err(e) => {
                log.emit(
                    Event::debug(events::PATH_REJECTED)
                        .field("path", p.display().to_string())
                        .text(format!("{}: {e:?}", p.display())),
                );
                continue;
            }
        };
        match w.convert_now(&rel) {
            // Every slot is busy: a later request tries again.
            Ok(Converted::Busy) | Ok(Converted::DiskLow) => break,
            Ok(_) => {}
            Err(e) => {
                log.emit(Event::error(e.event().unwrap_or(events::FS_ERROR)).path(&rel).err(&e));
                code = e.exit_code();
            }
        }
    }
    // A deploy that rewrote this original most likely rewrote them all: re-stamp the site now rather than one
    // request at a time (a page's images arrive together and find the slots busy). Also when this original itself
    // had to be converted (its record may lack the digest): the others may still be re-stamped.
    if w.met_rewritten() {
        if let Err(e) = w.restamp_sweep() {
            log.emit(Event::error(e.event().unwrap_or(events::FS_ERROR)).err(&e));
        }
    }
    code
}

#[cfg(test)]
mod tests;
