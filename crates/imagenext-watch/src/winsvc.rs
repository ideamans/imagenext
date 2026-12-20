//! The Windows service: `service install` registers `imagenext-watch`
//! (running as LocalService, `imagenext-watch.exe service run --config …`),
//! `service run` is its entry point.

use std::ffi::OsString;
use std::sync::OnceLock;
use std::time::Duration;

use imagenext_cli::load::Loaded;
use imagenext_cli::system::{self, Change, Check, Options, Step};
use imagenext_cli::Out;
use imagenext_core::exit;
use windows_service::service::{
    Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept,
    ServiceErrorControl, ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo,
    ServiceStartType, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};

const NAME: &str = "imagenext-watch";
const ACCOUNT: &str = "NT AUTHORITY\\LocalService";

static LOADED: OnceLock<Loaded> = OnceLock::new();

define_windows_service!(ffi_service_main, service_main);

pub fn start(l: Loaded) -> Result<i32, String> {
    let _ = LOADED.set(l);
    service_dispatcher::start(NAME, ffi_service_main)
        .map_err(|e| format!("not started by the service manager: {e}"))?;
    Ok(0)
}

fn service_main(_args: Vec<OsString>) {
    let Some(l) = LOADED.get() else { return };
    let stopper = crate::serve::Stopper::default();
    let s2 = stopper.clone();
    let handle = service_control_handler::register(NAME, move |c| match c {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            s2.request();
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    });
    let Ok(handle) = handle else { return };
    let status = |state, code: u32| ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: if state == ServiceState::Running {
            ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
        } else {
            ServiceControlAccept::empty()
        },
        exit_code: ServiceExitCode::Win32(code),
        checkpoint: 0,
        wait_hint: Duration::from_secs(10),
        process_id: None,
    };
    let _ = handle.set_service_status(status(ServiceState::Running, 0));
    let log = crate::logger(&l.config, false);
    let path = l.path.clone().unwrap_or_default();
    let code = crate::serve::run(l.config.clone(), &path, log, stopper, crate::VERSION);
    let _ = handle.set_service_status(status(ServiceState::Stopped, code as u32));
}

/// Restart after a failure (as systemd's `Restart=on-failure`): three times,
/// 5 seconds apart; the count resets after a day without failures. Also when
/// the service stops itself with an error exit code (not only on a crash).
pub fn set_recovery(s: &Service) -> Result<(), String> {
    let restart = ServiceAction {
        action_type: ServiceActionType::Restart,
        delay: Duration::from_secs(5),
    };
    s.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86_400)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![restart.clone(), restart.clone(), restart]),
    })
    .map_err(|e| format!("failure actions: {e}"))?;
    s.set_failure_actions_on_non_crash_failures(true)
        .map_err(|e| format!("failure actions: {e}"))
}

/// `C:\imagenext\x.exe` for `\\?\C:\imagenext\x.exe` (what `canonicalize` gives).
pub fn plain_path(p: &std::path::Path) -> std::path::PathBuf {
    let s = p.display().to_string();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => std::path::PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

/// Gives `LocalService` modify access (inherited) to a directory the service writes.
fn grant_local_service(dir: &std::path::Path) -> Result<(), String> {
    let d = dir.display().to_string();
    match std::process::Command::new("icacls")
        .args([d.as_str(), "/grant", "*S-1-5-19:(OI)(CI)M", "/T", "/Q"])
        .output()
    {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(format!("icacls {d}: {}", String::from_utf8_lossy(&o.stderr).trim())),
        Err(e) => Err(format!("icacls: {e}")),
    }
}

/// The ACL of a directory only the service, SYSTEM and Administrators use (the state): inherited entries
/// removed (under ProgramData, any signed-in user may create files and would keep write access to them),
/// then SYSTEM and Administrators full control, LocalService modify, all inherited by what is created inside.
fn grant_private(dir: &std::path::Path) -> Result<(), String> {
    let d = dir.display().to_string();
    match std::process::Command::new("icacls")
        .args([
            d.as_str(),
            "/inheritance:r",
            "/grant:r",
            "*S-1-5-18:(OI)(CI)F",
            "*S-1-5-32-544:(OI)(CI)F",
            "*S-1-5-19:(OI)(CI)M",
            "/T",
            "/Q",
        ])
        .output()
    {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(format!("icacls {d}: {}", String::from_utf8_lossy(&o.stderr).trim())),
        Err(e) => Err(format!("icacls: {e}")),
    }
}

/// The directories the service writes: the site's directory (state) and
/// `cache_dir`.
fn service_dirs(l: &Loaded) -> Vec<std::path::PathBuf> {
    let site = imagenext_core::Platform::current().site_dir(&l.config.site);
    let state = if l.config.state_dir.starts_with(&site) {
        site
    } else {
        l.config.state_dir.clone()
    };
    vec![state, l.config.cache_dir.clone()]
}

fn manager(access: ServiceManagerAccess) -> Result<ServiceManager, String> {
    ServiceManager::local_computer(None::<&str>, access).map_err(|e| e.to_string())
}

pub fn install(out: &Out, l: &Loaded, opts: Options) -> i32 {
    let exe = plain_path(&crate::service::exe());
    let cfgp = plain_path(&l.path.clone().unwrap_or_default());
    let existing = manager(ServiceManagerAccess::CONNECT)
        .ok()
        .and_then(|m| m.open_service(NAME, ServiceAccess::QUERY_CONFIG).ok())
        .and_then(|s| s.query_config().ok());
    if let Some(c) = &existing {
        let ours = c.executable_path.to_string_lossy().contains("imagenext-watch");
        if ours && c.executable_path == exe {
            let msg = "The imagenext-watch service is already registered: nothing to do.\nStart it with: Start-Service imagenext-watch";
            out.line(msg);
            return exit::OK;
        }
    }
    let dirs = service_dirs(l);
    let mut grant = Step::new(format!(
        "create {} and {} (if missing) and give LocalService modify access",
        l.config.state_dir.display(),
        l.config.cache_dir.display()
    ));
    grant = grant.detail(format!(
        "icacls {} /inheritance:r /grant:r SYSTEM, Administrators: F, LocalService: M /T",
        dirs[0].display()
    ));
    grant = grant.detail(format!("icacls {} /grant *S-1-5-19:(OI)(CI)M /T", dirs[1].display()));
    let steps = vec![
        grant,
        Step::new(format!(
            "register the Windows service {NAME} ({})",
            if existing.is_some() { "replace" } else { "new" }
        ))
        .detail(format!("account {ACCOUNT}, starts automatically at boot"))
        .detail("restarts after a failure (3 times, 5 seconds apart)")
        .detail(format!("{} service run --config {}", exe.display(), cfgp.display())),
    ];
    let checks = {
        let existing = existing.clone();
        move || {
            let mut v = Vec::new();
            v.push(
                match manager(ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE) {
                    Ok(_) => Check::ok("running as Administrator; the service manager can be reached"),
                    Err(e) => Check::fail(
                        format!("cannot open the service manager: {e}"),
                        Some("run it in an elevated PowerShell".into()),
                    ),
                },
            );
            v.push(Check::ok(format!("{} is valid", l.describe())));
            v.push(Check::ok(format!(
                "LocalService needs to read {} (not checked: Users can read it by default)",
                l.config.root.display(),
            )));
            v.push(
                if l.config.cache_dir.exists() || l.config.cache_dir.parent().is_some_and(|p| p.is_dir()) {
                    Check::ok(format!(
                        "{} can be created and handed to LocalService",
                        l.config.cache_dir.display()
                    ))
                } else {
                    Check::fail(
                        format!(
                            "the parent of cache_dir {} does not exist",
                            l.config.cache_dir.display()
                        ),
                        Some("check root and cache_dir in the configuration".into()),
                    )
                },
            );
            v.push(match &existing {
                Some(c) if !c.executable_path.to_string_lossy().contains("imagenext-watch") => Check::fail(
                    format!("a service named {NAME} exists that image/next did not register"),
                    None,
                ),
                _ => Check::ok(format!("no other service is named {NAME}")),
            });
            v
        }
    };
    let act = move || -> Result<String, String> {
        imagenext_core::prepare::prepare_site(&l.config, &imagenext_core::Platform::current(), None, false)
            .map_err(|e| e.to_string())?;
        // The state is the service's own; the cache is in the document root, which IIS reads by inheritance.
        grant_private(&dirs[0])?;
        grant_local_service(&dirs[1])?;
        let m = manager(ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)?;
        let info = ServiceInfo {
            name: OsString::from(NAME),
            display_name: OsString::from("image/next watch"),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: exe.clone(),
            launch_arguments: vec![
                OsString::from("service"),
                OsString::from("run"),
                OsString::from("--config"),
                cfgp.clone().into_os_string(),
            ],
            dependencies: vec![],
            account_name: Some(OsString::from(ACCOUNT)),
            account_password: None,
        };
        let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::START;
        let svc = if existing.is_some() {
            let s = m.open_service(NAME, access).map_err(|e| e.to_string())?;
            s.change_config(&info).map_err(|e| e.to_string())?;
            s
        } else {
            m.create_service(&info, access).map_err(|e| e.to_string())?
        };
        let _ = svc.set_description("image/next: converts images to WebP / AVIF as they change");
        set_recovery(&svc)?;
        Ok("Done. Start it with: Start-Service imagenext-watch".into())
    };
    system::run(
        out,
        opts,
        Change {
            steps,
            will_not: vec!["It will not start the service now.".into()],
            checks: Box::new(checks),
            act: Box::new(act),
        },
    )
}

pub fn uninstall(out: &Out, opts: Options) -> i32 {
    let svc = manager(ServiceManagerAccess::CONNECT).ok().and_then(|m| {
        m.open_service(NAME, ServiceAccess::QUERY_CONFIG | ServiceAccess::QUERY_STATUS)
            .ok()
    });
    let Some(svc) = svc else {
        out.line(format!("No service named {NAME}: nothing to do."));
        return exit::OK;
    };
    let running = svc
        .query_status()
        .map(|s| s.current_state != ServiceState::Stopped)
        .unwrap_or(false);
    let ours = svc
        .query_config()
        .map(|c| c.executable_path.to_string_lossy().contains("imagenext-watch"))
        .unwrap_or(false);
    let mut steps = Vec::new();
    if running {
        steps.push(Step::new(format!("stop the service {NAME}")));
    }
    steps.push(Step::new(format!("remove the service {NAME}")));
    let checks = move || {
        vec![
            match manager(ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE) {
                Ok(_) => Check::ok("running as Administrator"),
                Err(e) => Check::fail(
                    format!("cannot open the service manager: {e}"),
                    Some("run it in an elevated PowerShell".into()),
                ),
            },
            if ours {
                Check::ok(format!("{NAME} was registered by service install"))
            } else {
                Check::fail(format!("{NAME} was not registered by image/next"), None)
            },
        ]
    };
    let act = move || -> Result<String, String> {
        let m = manager(ServiceManagerAccess::CONNECT)?;
        let s = m
            .open_service(
                NAME,
                ServiceAccess::STOP | ServiceAccess::DELETE | ServiceAccess::QUERY_STATUS,
            )
            .map_err(|e| e.to_string())?;
        if running {
            let _ = s.stop();
            for _ in 0..30 {
                if s.query_status()
                    .map(|x| x.current_state == ServiceState::Stopped)
                    .unwrap_or(true)
                {
                    break;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }
        s.delete().map_err(|e| e.to_string())?;
        Ok("Done. The configuration, the cache and the state directory were left in place.".into())
    };
    system::run(
        out,
        opts,
        Change {
            steps,
            will_not: vec!["It will not remove the configuration, the cache or the state directory.".into()],
            checks: Box::new(checks),
            act: Box::new(act),
        },
    )
}
