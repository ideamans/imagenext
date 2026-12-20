//! Linux: the systemd unit.

use std::path::{Path, PathBuf};

use imagenext_core::perms::{self, User};
use imagenext_core::Platform;

use super::access::{can, group_name, site_dirs_ok, Need};
use super::{
    changed_lines, default_user, prepare_step, render, write_file_step, Change, Check, Host, Opts, Planned, Step,
    UNIT_TEMPLATE, WRITTEN_MARKER,
};

pub const UNIT: &str = "/etc/systemd/system/imagenext-server.service";
const PACKAGE_UNITS: [&str; 2] = [
    "/usr/lib/systemd/system/imagenext-server.service",
    "/lib/systemd/system/imagenext-server.service",
];

fn absolute(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

fn package_unit(host: &Host) -> Option<&'static str> {
    PACKAGE_UNITS.into_iter().find(|p| host.path(p).exists())
}

/// Checks shared by install: root, systemd, configuration, user and access.
pub(crate) fn common_checks(
    host: &Host,
    config: &Path,
    bin: &Path,
    user_name: &str,
    init_ok: (bool, &str),
) -> Vec<Check> {
    let mut v = vec![Check::from(
        host.sys.is_root(),
        "running as root",
        "not running as root",
        "run it with sudo",
    )];
    v.push(Check::from(
        init_ok.0,
        init_ok.1.to_string(),
        format!("no {}", init_ok.1),
        "",
    ));
    let cfg = crate::run::load(config, None);
    match &cfg {
        Ok(_) => v.push(Check::ok(format!("{} is valid", config.display()))),
        Err(e) => v.push(Check::fail(
            format!("{} is invalid: {e}", config.display()),
            "fix it, then run `imagenext-server check`",
        )),
    }
    let user: Option<User> = match perms::lookup_user(user_name) {
        Ok(u) => {
            v.push(Check::ok(format!("user {user_name} exists")));
            Some(u)
        }
        Err(_) => {
            v.push(Check::fail(
                format!("user {user_name} does not exist"),
                "install the web server first, or pass --user <the web server's user>",
            ));
            None
        }
    };
    let (Some(u), Ok(cfg)) = (user, cfg) else {
        return v;
    };
    let readable = can(&u, bin, Need::Read) && can(&u, config, Need::Read);
    v.push(Check::from(
        readable,
        format!("{user_name} can read {} and {}", bin.display(), config.display()),
        format!("{user_name} cannot read {} or {}", bin.display(), config.display()),
        format!("chmod o+r {} (or chgrp {user_name})", config.display()),
    ));
    if cfg.server.as_ref().is_some_and(|s| s.origin.is_none()) {
        v.push(Check::from(
            can(&u, &cfg.root, Need::Read),
            format!("{user_name} can read {}", cfg.root.display()),
            format!("{user_name} cannot read {}", cfg.root.display()),
            format!("give {user_name} read access to the document root"),
        ));
    }
    let platform: &Platform = &host.platform;
    let dirs = imagenext_core::prepare::site_dirs(&cfg, platform);
    match site_dirs_ok(&dirs, &u) {
        Ok(()) => v.push(Check::ok(format!(
            "{} can be created (or is already {user_name}'s)",
            platform.site_dir(&cfg.site).display()
        ))),
        Err(e) => v.push(Check::fail(
            e,
            format!("sudo chown -R {user_name}: {}", platform.site_dir(&cfg.site).display()),
        )),
    }
    v
}

pub fn plan_install(opts: &Opts, host: &Host) -> Planned {
    let unit = host.path(UNIT);
    if let Some(p) = package_unit(host) {
        return Planned::Nothing(format!(
            "The imagenext-server package already installed the service ({p}); nothing to do.\nStart it with: sudo systemctl enable --now imagenext-server"
        ));
    }
    let bin = host.bin_or("/usr/bin/imagenext-server");
    let config = absolute(&opts.config);
    let user_name = opts.user.clone().unwrap_or_else(default_user);
    let group = perms::lookup_user(&user_name)
        .map(|u| group_name(u.gid))
        .unwrap_or_else(|_| user_name.clone());
    let content = render(UNIT_TEMPLATE, WRITTEN_MARKER, &bin, &config, &user_name, &group);
    let existing = std::fs::read_to_string(&unit).ok();
    if existing.as_deref() == Some(content.as_str()) {
        return Planned::Nothing(format!("{UNIT} is already up to date; nothing to do."));
    }
    let mut steps: Vec<Step> = Vec::new();
    if let Ok(cfg) = crate::run::load(&config, None) {
        if let Some(s) = prepare_step(&cfg, &host.platform, &user_name) {
            steps.push(s);
        }
    }
    let (text, detail) = match &existing {
        None => (
            format!("write {UNIT} (new)"),
            vec![
                format!("User={user_name}"),
                format!("ExecStart={} --config {}", bin.display(), config.display()),
            ],
        ),
        Some(old) => (format!("write {UNIT} (replace)"), changed_lines(old, &content)),
    };
    steps.push(write_file_step(text, unit, content, 0o644, detail));
    let sys = host.sys.clone();
    steps.push(Step::new("run systemctl daemon-reload", move || {
        sys.run("systemctl", &["daemon-reload"])
    }));
    let foreign = existing.as_ref().is_some_and(|e| !e.contains(WRITTEN_MARKER));
    let host = host.clone();
    let checks = move || {
        let mut v = common_checks(
            &host,
            &config,
            &bin,
            &user_name,
            (host.path("/run/systemd/system").is_dir(), "systemd is running"),
        );
        v.push(Check::from(
            !foreign,
            "no other unit is named imagenext-server.service",
            format!("{UNIT} exists and was not written by image/next"),
            "remove or rename it first",
        ));
        v
    };
    Planned::Change(Change {
        steps,
        wont: vec!["It will not enable or start the service.".into()],
        checks: Box::new(checks),
        done: "Done. Start it with: sudo systemctl enable --now imagenext-server".into(),
    })
}

pub fn plan_uninstall(_opts: &Opts, host: &Host) -> Planned {
    let unit = host.path(UNIT);
    let existing = match std::fs::read_to_string(&unit) {
        Ok(s) => s,
        Err(_) => {
            return match package_unit(host) {
                Some(p) => Planned::Refused(format!(
                    "The service was installed by the imagenext-server package ({p}): remove the package instead (apt remove / dnf remove imagenext-server)."
                )),
                None => Planned::Nothing(format!("{UNIT} does not exist; nothing to do.")),
            }
        }
    };
    if !existing.contains(WRITTEN_MARKER) {
        return Planned::Refused(format!(
            "{UNIT} was not written by `imagenext-server service install`; remove it yourself."
        ));
    }
    let mut steps = Vec::new();
    let says = |args: &[&str]| host.sys.query("systemctl", args).is_some();
    let active = says(&["is-active", "--quiet", "imagenext-server"]);
    let enabled = says(&["is-enabled", "--quiet", "imagenext-server"]);
    if active || enabled {
        let (sys, sys2) = (host.sys.clone(), host.sys.clone());
        steps.push(
            Step::new(
                "stop and disable imagenext-server (systemctl disable --now)",
                move || sys.run("systemctl", &["disable", "--now", "imagenext-server"]),
            )
            .undo(move || {
                if enabled {
                    let _ = sys2.run("systemctl", &["enable", "imagenext-server"]);
                }
                if active {
                    let _ = sys2.run("systemctl", &["start", "imagenext-server"]);
                }
            }),
        );
    }
    let backup = existing.clone();
    let unit2 = unit.clone();
    steps.push(
        Step::new(format!("remove {UNIT}"), move || {
            std::fs::remove_file(&unit).map_err(|e| format!("{UNIT}: {e}"))
        })
        .undo(move || {
            let _ = std::fs::write(&unit2, backup);
        }),
    );
    let sys = host.sys.clone();
    steps.push(Step::new("run systemctl daemon-reload", move || {
        sys.run("systemctl", &["daemon-reload"])
    }));
    let root = host.sys.is_root();
    Planned::Change(Change {
        steps,
        wont: vec!["It will leave server.toml, the cache and the state directory in place.".into()],
        checks: Box::new(move || {
            vec![
                Check::from(root, "running as root", "not running as root", "run it with sudo"),
                Check::ok(format!("{UNIT} was written by service install")),
            ]
        }),
        done: "Done. The service is removed.".into(),
    })
}
