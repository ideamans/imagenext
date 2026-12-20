//! Running the daemon in the foreground (also under systemd, rc.d and as a
//! Windows service).

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::time::Duration;

use imagenext_core::config::Listen;
use imagenext_core::log::{events, Event, Sink};
use imagenext_core::{exit, Config, Form, Logger};

use crate::app::App;
use crate::net::Bound;

pub type Stop = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Loads the settings (with `--listen` applied).
pub fn load(path: &Path, listen: Option<&str>) -> Result<Config, imagenext_core::Error> {
    let mut cfg = Config::load(Form::Server, path)?;
    if let Some(l) = listen {
        let l = Listen::parse(l).map_err(imagenext_core::Error::Config)?;
        if let Some(s) = cfg.server.as_mut() {
            s.listen = l;
        }
    }
    Ok(cfg)
}

/// Runs until SIGTERM / SIGINT (or `stop`), returns the exit code.
/// `default_sink`: stderr, or a file for a Windows service.
pub fn run(config_path: &Path, listen: Option<&str>, default_sink: Sink, stop: Option<Stop>) -> i32 {
    let cfg = match load(config_path, listen) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("imagenext-server: {}: {e}", config_path.display());
            return e.exit_code();
        }
    };
    let log = Logger::from_config("server", &cfg, default_sink);
    let rt = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("imagenext-server: {e}");
            return exit::RUNTIME;
        }
    };
    let listen_on = cfg.server.as_ref().map(|s| s.listen.clone()).expect("server settings");
    let app = match App::start(cfg, log.clone()) {
        Ok(a) => a,
        Err(e) => {
            log.emit(Event::error(e.event().unwrap_or(events::FS_ERROR)).err(&e));
            eprintln!("imagenext-server: {e}");
            return e.exit_code();
        }
    };
    let log2 = log.clone();
    let code = rt.block_on(async move {
        let log = log2;
        // The handlers are in place before the port opens (clients and service managers take an
        // open port for "started"): a SIGTERM / Ctrl+Break right after it must not meet the
        // default action, which ends the process without finishing conversions.
        let sig = signals(log.clone());
        let bound = match Bound::new(&listen_on).await {
            Ok(b) => b,
            Err(e) => {
                let msg = format!("cannot listen on {listen_on}: {e}");
                log.emit(Event::error(events::FS_ERROR).err(&msg));
                eprintln!("imagenext-server: {msg}");
                return exit::RUNTIME;
            }
        };
        let mode = match app.cfg.server.as_ref().and_then(|s| s.origin.as_ref()) {
            Some(o) => format!("proxy {}", o.url),
            None => "local".to_string(),
        };
        log.emit(
            Event::info(events::START)
                .field("version", env!("CARGO_PKG_VERSION"))
                .field("config", config_path.display().to_string())
                .field("listen", listen_on.to_string())
                .field("mode", mode.clone())
                .text(format!(
                    "imagenext-server {} on {listen_on} ({mode}), root {}, cache {}",
                    env!("CARGO_PKG_VERSION"),
                    app.cfg.root.display(),
                    app.cfg.cache_dir.display()
                )),
        );
        let flusher = {
            let log = log.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    log.flush(false);
                }
            })
        };
        let stop: Stop = match stop {
            Some(s) => Box::pin(async move {
                tokio::select! { _ = s => {}, _ = sig => {} }
            }),
            None => Box::pin(sig),
        };
        bound.serve(app, stop).await;
        flusher.abort();
        if let Some(p) = app.pool() {
            let _ = tokio::task::spawn_blocking(move || p.shutdown()).await;
        }
        exit::OK
    });
    log.emit(Event::info(events::STOP).field("version", env!("CARGO_PKG_VERSION")));
    log.flush(true);
    code
}

/// Completes on SIGTERM or SIGINT (Windows: Ctrl+C or Ctrl+Break). SIGHUP reopens the log file (the file sink
/// opens it for every line, so there is nothing else to do). The handlers are
/// installed when this is called (inside the runtime), not when it is first polled.
fn signals(log: Logger) -> impl Future<Output = ()> + Send {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
        let mut int = signal(SignalKind::interrupt()).expect("SIGINT handler");
        let mut hup = signal(SignalKind::hangup()).expect("SIGHUP handler");
        async move {
            loop {
                tokio::select! {
                    _ = term.recv() => return,
                    _ = int.recv() => return,
                    _ = hup.recv() => log.emit(Event::debug("log.reopen").text("SIGHUP: log file reopened")),
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        // Ctrl+C, and Ctrl+Break: the only console event another process can send to a
        // process group (the integration tests stop the server with it, so that conversions
        // in progress finish, as on SIGTERM).
        // Both are registered here, before the port opens: an event that arrives before the
        // registration meets the default action, which ends the process at once.
        let mut brk = tokio::signal::windows::ctrl_break().expect("Ctrl+Break handler");
        let mut int = tokio::signal::windows::ctrl_c().expect("Ctrl+C handler");
        async move {
            let _ = log;
            tokio::select! {
                _ = int.recv() => {}
                _ = brk.recv() => {}
            }
        }
    }
}
