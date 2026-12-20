//! Windows: the `imagenext-server` service, run as `LocalService`, and the
//! service entry point (`imagenext-server --service --config <path>`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use windows_service::service::{
    ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept, ServiceErrorControl,
    ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState,
    ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};

use super::{prepare_step, run_cmd, Change, Check, Opts, Planned, Step};

pub const NAME: &str = "imagenext-server";
/// The display name marks a service `service install` registered.
pub const DISPLAY: &str = "image/next server";
const DESCRIPTION: &str =
    "image/next: serves WebP/AVIF variants behind the web server. Registered by `imagenext-server service install`.";
const ACCOUNT: &str = r"NT AUTHORITY\LocalService";

/// The ACL of a directory only the service, SYSTEM and Administrators use (the site's directory: state and cache, which only the server reads): inherited entries
/// removed (under ProgramData, any signed-in user may create files and would keep write access to them),
/// then SYSTEM and Administrators full control, LocalService modify, all inherited by what is created inside.
pub fn grant_local_service(dir: &Path) -> Result<(), String> {
    let d = dir.display().to_string();
    run_cmd(
        "icacls",
        &[
            &d,
            "/inheritance:r",
            "/grant:r",
            "*S-1-5-18:(OI)(CI)F",
            "*S-1-5-32-544:(OI)(CI)F",
            "*S-1-5-19:(OI)(CI)M",
            "/T",
            "/Q",
        ],
    )
}

fn manager(access: ServiceManagerAccess) -> Result<ServiceManager, String> {
    ServiceManager::local_computer(None::<&str>, access).map_err(|e| e.to_string())
}

/// `Some(true)`: ours; `Some(false)`: someone else's; `None`: no such service.
fn existing() -> Option<(bool, String)> {
    let m = manager(ServiceManagerAccess::CONNECT).ok()?;
    let s = m.open_service(NAME, ServiceAccess::QUERY_CONFIG).ok()?;
    let c = s.query_config().ok()?;
    Some((
        c.display_name == OsString::from(DISPLAY),
        c.executable_path.display().to_string(),
    ))
}

fn is_admin() -> bool {
    manager(ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE).is_ok()
}

pub fn plan_install(opts: &Opts) -> Planned {
    let bin = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("imagenext-server.exe"));
    let config = std::path::absolute(&opts.config).unwrap_or_else(|_| opts.config.clone());
    let current = existing();
    if let Some((true, path)) = &current {
        if path.contains(&bin.display().to_string()) && path.contains(&config.display().to_string()) {
            return Planned::Nothing(format!("The {NAME} service is already registered; nothing to do."));
        }
    }
    let mut steps: Vec<Step> = Vec::new();
    let cfg = crate::run::load(&config, None);
    if let Ok(c) = &cfg {
        if let Some(s) = prepare_step(c, &imagenext_core::Platform::current(), "LocalService") {
            steps.push(s);
        }
    }
    let replace = matches!(current, Some((true, _)));
    let (b2, c2) = (bin.clone(), config.clone());
    steps.push(
        Step::new(
            format!(
                "register the {NAME} service ({})",
                if replace { "replace" } else { "new" }
            ),
            move || register(&b2, &c2, replace),
        )
        .detail(vec![
            format!("runs {} --service --config {}", bin.display(), config.display()),
            "as LocalService, started automatically at boot".into(),
            "restarts after a failure (3 times, 5 seconds apart)".into(),
        ])
        .undo(move || {
            if !replace {
                let _ = delete();
            }
        }),
    );
    let foreign = matches!(current, Some((false, _)));
    let checks = move || {
        let mut v = vec![Check::from(
            is_admin(),
            "running as Administrator",
            "not running as Administrator",
            "run it from an elevated PowerShell",
        )];
        v.push(Check::from(
            manager(ServiceManagerAccess::CONNECT).is_ok(),
            "the service manager can be reached",
            "cannot reach the service manager",
            "",
        ));
        match &cfg {
            Ok(c) => {
                v.push(Check::ok(format!("{} is valid", config.display())));
                if c.server.as_ref().is_some_and(|s| s.origin.is_none()) {
                    v.push(Check::ok(format!(
                        "LocalService needs read access to {} (not checked: grant it if the files are not readable by Users)",
                        c.root.display()
                    )));
                }
                if c.log.file.is_none() {
                    v.push(Check::ok(
                        "log.file is not set: the service logs to <site directory>\\imagenext-server.log",
                    ));
                }
            }
            Err(e) => v.push(Check::fail(
                format!("{} is invalid: {e}", config.display()),
                "fix it, then run `imagenext-server check`",
            )),
        }
        v.push(Check::from(
            !foreign,
            format!("no other service is named {NAME}"),
            format!("a service named {NAME} exists that image/next did not register"),
            "remove it first (sc.exe delete imagenext-server)",
        ));
        v
    };
    Planned::Change(Change {
        steps,
        wont: vec!["It will not start the service.".into()],
        checks: Box::new(checks),
        done: format!("Done. Start it with: Start-Service {NAME}"),
    })
}

fn register(bin: &Path, config: &Path, replace: bool) -> Result<(), String> {
    let info = ServiceInfo {
        name: NAME.into(),
        display_name: DISPLAY.into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: bin.to_path_buf(),
        launch_arguments: vec!["--service".into(), "--config".into(), config.as_os_str().to_owned()],
        dependencies: vec![],
        account_name: Some(ACCOUNT.into()),
        account_password: None,
    };
    let m = manager(ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)?;
    let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::START;
    let s = if replace {
        let s = m.open_service(NAME, access).map_err(|e| e.to_string())?;
        s.change_config(&info).map_err(|e| e.to_string())?;
        s
    } else {
        m.create_service(&info, access).map_err(|e| e.to_string())?
    };
    s.set_description(DESCRIPTION).map_err(|e| e.to_string())?;
    // Restart after a failure (as systemd's Restart=on-failure): three times, 5 seconds apart, the count
    // reset after a day; also when the service stops itself with an error exit code.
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

fn delete() -> Result<(), String> {
    let m = manager(ServiceManagerAccess::CONNECT)?;
    let s = m
        .open_service(
            NAME,
            ServiceAccess::DELETE | ServiceAccess::STOP | ServiceAccess::QUERY_STATUS,
        )
        .map_err(|e| e.to_string())?;
    if s.query_status()
        .is_ok_and(|st| st.current_state != ServiceState::Stopped)
    {
        let _ = s.stop();
        for _ in 0..50 {
            if s.query_status()
                .is_ok_and(|st| st.current_state == ServiceState::Stopped)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    s.delete().map_err(|e| e.to_string())
}

pub fn plan_uninstall(_opts: &Opts) -> Planned {
    match existing() {
        None => Planned::Nothing(format!("There is no {NAME} service; nothing to do.")),
        Some((false, _)) => Planned::Refused(format!(
            "The {NAME} service was not registered by `imagenext-server service install`; remove it yourself."
        )),
        Some((true, _)) => Planned::Change(Change {
            steps: vec![Step::new(format!("stop and remove the {NAME} service"), delete)],
            wont: vec!["It will leave server.toml, the cache and the state directory in place.".into()],
            checks: Box::new(|| {
                vec![
                    Check::from(
                        is_admin(),
                        "running as Administrator",
                        "not running as Administrator",
                        "run it from an elevated PowerShell",
                    ),
                    Check::ok(format!("the {NAME} service was registered by service install")),
                ]
            }),
            done: "Done. The service is removed.".into(),
        }),
    }
}

define_windows_service!(ffi_service_main, service_main);

/// Called by `main` for `--service`: hands the process to the service
/// control manager.
pub fn run_service() -> i32 {
    match service_dispatcher::start(NAME, ffi_service_main) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("imagenext-server: --service is for the service control manager: {e}");
            imagenext_core::exit::RUNTIME
        }
    }
}

fn config_from_args() -> PathBuf {
    let args: Vec<OsString> = std::env::args_os().collect();
    args.iter()
        .position(|a| a == "--config")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            imagenext_core::config::locate(imagenext_core::Form::Server, None, &imagenext_core::Platform::current()).0
        })
}

fn service_main(_args: Vec<OsString>) {
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let tx = std::sync::Mutex::new(Some(tx));
    let handler = move |c| match c {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            if let Some(t) = tx.lock().unwrap().take() {
                let _ = t.send(());
            }
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let Ok(status) = service_control_handler::register(NAME, handler) else {
        return;
    };
    let set = |state, accept, code| {
        let _ = status.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: accept,
            exit_code: ServiceExitCode::Win32(code),
            checkpoint: 0,
            wait_hint: Duration::from_secs(30),
            process_id: None,
        });
    };
    set(
        ServiceState::Running,
        ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
        0,
    );
    let config = config_from_args();
    // A service has no stderr: without log.file, log next to the site's data.
    let sink = imagenext_core::log::Sink::File {
        path: imagenext_core::Platform::current()
            .site_base
            .join("imagenext-server.log"),
        max_bytes: 10 * 1024 * 1024,
        keep: 5,
    };
    let code = crate::run::run(
        &config,
        None,
        sink,
        Some(Box::pin(async move {
            let _ = rx.await;
        })),
    );
    set(ServiceState::Stopped, ServiceControlAccept::empty(), code as u32);
}
