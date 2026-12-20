//! `imagenext-server`: see the crate docs and `docs/en/server/`.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use imagenext_core::config::{self, Found};
use imagenext_core::log::Sink;
use imagenext_core::{exit, Form, Platform};
use imagenext_server::{check, run, service};

#[derive(Parser)]
#[command(
    name = "imagenext-server",
    version,
    about = "image/next server: serves WebP/AVIF variants behind a web server (local mode) or a CDN (proxy mode), and converts after the response.",
    after_help = "Without a command it runs in the foreground (systemd, rc.d and the Windows service run it this way).\nManual: server/ in the image/next documentation; `imagenext-server llm` prints a reference for AI agents."
)]
struct Cli {
    /// The settings file. Default: $IMAGENEXT_CONFIG, then /etc/imagenext/server.toml
    /// (FreeBSD /usr/local/etc/imagenext, Windows %ProgramData%\imagenext).
    #[arg(long, global = true, value_name = "PATH")]
    config: Option<PathBuf>,
    /// Overrides `listen` (host:port or unix:/path).
    #[arg(long, value_name = "ADDR")]
    listen: Option<String>,
    /// Run as a Windows service (used by the service control manager).
    #[arg(long, hide = true)]
    service: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run in the foreground (the default).
    #[command(hide = true)]
    Run,
    /// Check the settings and whether this user can run the daemon with them; changes nothing.
    Check,
    /// Create the site's directory and hand it to the service user (run as root; the unit does it before start).
    Prepare(PrepareArgs),
    /// Print the version of the program, the core, the cache layout and the encoders.
    Version,
    /// Print a reference for AI agents (commands, settings, behavior, pitfalls).
    Llm,
    /// Register or remove the service (archives and Windows; packages ship it).
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },
}

#[derive(Args)]
struct PrepareArgs {
    /// The user to hand the directories to. Default: the unit's User ($USER), else the web server's user.
    #[arg(long)]
    user: Option<String>,
    /// Only print what would be done.
    #[arg(long)]
    dry_run: bool,
}

#[derive(Subcommand)]
enum ServiceAction {
    /// Write and register the service (does not start it).
    Install(ServiceArgs),
    /// Stop and remove the service written by `service install` (keeps the settings, cache and state).
    Uninstall(ServiceArgs),
}

#[derive(Args)]
struct ServiceArgs {
    /// The user the service runs as (Linux / FreeBSD). Default: the web server's user.
    #[arg(long)]
    user: Option<String>,
    /// Do not ask; the plan is still printed and the checks still run.
    #[arg(long, conflicts_with = "dry_run")]
    yes: bool,
    /// Print the plan and run the checks; change nothing (exit 0 if every check passes, else 5).
    #[arg(long)]
    dry_run: bool,
    /// Print the plan and the checks as JSON.
    #[arg(long)]
    json: bool,
}

fn main() {
    let cli = Cli::parse();
    let platform = Platform::current();
    let (config_path, found) = config::locate(Form::Server, cli.config.as_deref(), &platform);
    let code = match cli.command {
        None | Some(Command::Run) => {
            if cli.service {
                run_service()
            } else {
                run::run(&config_path, cli.listen.as_deref(), Sink::Stderr, None)
            }
        }
        Some(Command::Check) => check::check(&config_path, found, cli.listen.as_deref()),
        Some(Command::Prepare(a)) => prepare(&config_path, found, &platform, a),
        Some(Command::Version) => {
            let v = imagenext_codec::versions();
            println!("imagenext-server {}", env!("CARGO_PKG_VERSION"));
            println!("core {}", imagenext_core::CORE_VERSION);
            println!("cache layout {}", imagenext_core::settings::LAYOUT_VERSION);
            println!("libwebp {}, libavif {}, aom {}", v.libwebp, v.libavif, v.aom);
            exit::OK
        }
        Some(Command::Llm) => {
            print!("{}", imagenext_server::LLM_REFERENCE);
            exit::OK
        }
        Some(Command::Service { action }) => {
            let (a, install) = match action {
                ServiceAction::Install(a) => (a, true),
                ServiceAction::Uninstall(a) => (a, false),
            };
            let opts = service::Opts {
                config: config_path,
                user: a.user,
                yes: a.yes,
                dry_run: a.dry_run,
                json: a.json,
            };
            if install {
                service::install(&opts)
            } else {
                service::uninstall(&opts)
            }
        }
    };
    std::process::exit(code);
}

#[cfg(windows)]
fn run_service() -> i32 {
    service::windows::run_service()
}

#[cfg(not(windows))]
fn run_service() -> i32 {
    eprintln!("imagenext-server: --service is for Windows only");
    exit::CONFIG
}

fn prepare(path: &std::path::Path, found: Found, platform: &Platform, a: PrepareArgs) -> i32 {
    let _ = found;
    let cfg = match run::load(path, None) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("imagenext-server prepare: {}: {e}", path.display());
            return e.exit_code();
        }
    };
    let user = if cfg!(windows) {
        None
    } else {
        service::prepare_user(a.user.as_deref())
    };
    match imagenext_core::prepare::prepare_site(&cfg, platform, user.as_deref(), a.dry_run) {
        Ok(done) => {
            let verb = if a.dry_run { "would create" } else { "created" };
            for d in &done.created {
                println!("{verb} {}", d.display());
            }
            // Quiet on every start of the service once the directories exist.
            if let (Some(u), true) = (&user, a.dry_run || !done.created.is_empty()) {
                let verb = if a.dry_run { "would hand over" } else { "handed over" };
                for d in &done.handed_over {
                    println!("{verb} {} to {u}", d.display());
                }
            }
            exit::OK
        }
        Err(e) => {
            eprintln!("imagenext-server prepare: {e}");
            e.exit_code()
        }
    }
}
