//! FreeBSD: the rc.d script (`daemon(8)`), enabled with `sysrc`.

use std::path::Path;

use super::systemd::common_checks;
use super::{
    changed_lines, default_user, prepare_step, render, write_file_step, Change, Check, Host, Opts, Planned, Step,
    PACKAGE_MARKER, RCD_TEMPLATE, WRITTEN_MARKER,
};

pub const SCRIPT: &str = "/usr/local/etc/rc.d/imagenext_server";
const DEFAULT_CONFIG: &str = "/usr/local/etc/imagenext/server.toml";

fn sysrc_get(host: &Host, var: &str) -> Option<String> {
    host.sys.query("sysrc", &["-n", var])
}

/// `sysrc var=value`, undone by restoring the previous value (or `-x`).
fn sysrc_step(host: &Host, var: &str, value: &str) -> Step {
    let previous = sysrc_get(host, var);
    let (v1, v2) = (var.to_string(), var.to_string());
    let set = format!("{var}={value}");
    let (sys, sys2) = (host.sys.clone(), host.sys.clone());
    Step::new(format!("run sysrc {set}"), move || sys.run("sysrc", &[&set])).undo(move || {
        let _ = match previous {
            Some(p) => sys2.run("sysrc", &[&format!("{v2}={p}")]),
            None => sys2.run("sysrc", &["-x", &v1]),
        };
    })
}

pub fn plan_install(opts: &Opts, host: &Host) -> Planned {
    let script = host.path(SCRIPT);
    let existing = std::fs::read_to_string(&script).ok();
    if existing.as_deref().is_some_and(|e| e.contains(PACKAGE_MARKER)) {
        return Planned::Nothing(format!(
            "The imagenext-server package already installed {SCRIPT}; nothing to do.\nEnable it with: sysrc imagenext_server_enable=YES && service imagenext_server start"
        ));
    }
    let bin = host.bin_or("/usr/local/bin/imagenext-server");
    let config = std::path::absolute(&opts.config).unwrap_or_else(|_| opts.config.clone());
    let user_name = opts.user.clone().unwrap_or_else(default_user);
    // The script's defaults; settings that differ go to rc.conf.
    let content = render(
        RCD_TEMPLATE,
        WRITTEN_MARKER,
        &bin,
        Path::new(DEFAULT_CONFIG),
        "www",
        "www",
    );
    let mut steps: Vec<Step> = Vec::new();
    if let Ok(cfg) = crate::run::load(&config, None) {
        if let Some(s) = prepare_step(&cfg, &host.platform, &user_name) {
            steps.push(s);
        }
    }
    let mut wanted = vec![("imagenext_server_enable", "YES".to_string())];
    if config != Path::new(DEFAULT_CONFIG) {
        wanted.push(("imagenext_server_config", config.display().to_string()));
    }
    if user_name != "www" {
        wanted.push(("imagenext_server_user", user_name.clone()));
    }
    let up_to_date = existing.as_deref() == Some(content.as_str())
        && wanted
            .iter()
            .all(|(k, v)| sysrc_get(host, k).as_deref() == Some(v.as_str()));
    if up_to_date {
        return Planned::Nothing(format!("{SCRIPT} is already installed and enabled; nothing to do."));
    }
    if existing.as_deref() != Some(content.as_str()) {
        let (text, detail) = match &existing {
            None => (
                format!("write {SCRIPT} (new)"),
                vec![format!("runs {} as {user_name} through daemon(8)", bin.display())],
            ),
            Some(old) => (format!("write {SCRIPT} (replace)"), changed_lines(old, &content)),
        };
        steps.push(write_file_step(text, script, content, 0o555, detail));
    }
    for (k, v) in &wanted {
        steps.push(sysrc_step(host, k, v));
    }
    let foreign = existing.as_ref().is_some_and(|e| !e.contains(WRITTEN_MARKER));
    let host = host.clone();
    let checks = move || {
        let mut v = common_checks(
            &host,
            &config,
            &bin,
            &user_name,
            (host.path("/etc/rc.subr").exists(), "rc.d"),
        );
        v.push(Check::from(
            !foreign,
            "no other rc.d script is named imagenext_server",
            format!("{SCRIPT} exists and was not written by image/next"),
            "remove or rename it first",
        ));
        v
    };
    Planned::Change(Change {
        steps,
        wont: vec!["It will not start the service.".into()],
        checks: Box::new(checks),
        done: "Done. Start it with: service imagenext_server start".into(),
    })
}

pub fn plan_uninstall(_opts: &Opts, host: &Host) -> Planned {
    let script = host.path(SCRIPT);
    let existing = match std::fs::read_to_string(&script) {
        Ok(s) => s,
        Err(_) => return Planned::Nothing(format!("{SCRIPT} does not exist; nothing to do.")),
    };
    if existing.contains(PACKAGE_MARKER) {
        return Planned::Refused(format!(
            "{SCRIPT} was installed by the imagenext-server package: remove the package instead (pkg delete imagenext-server)."
        ));
    }
    if !existing.contains(WRITTEN_MARKER) {
        return Planned::Refused(format!(
            "{SCRIPT} was not written by `imagenext-server service install`; remove it yourself."
        ));
    }
    let mut steps = Vec::new();
    let running = host.sys.query("service", &["imagenext_server", "onestatus"]).is_some();
    if running {
        let (sys, sys2) = (host.sys.clone(), host.sys.clone());
        steps.push(
            Step::new("stop imagenext_server (service imagenext_server onestop)", move || {
                sys.run("service", &["imagenext_server", "onestop"])
            })
            .undo(move || {
                let _ = sys2.run("service", &["imagenext_server", "onestart"]);
            }),
        );
    }
    for var in [
        "imagenext_server_enable",
        "imagenext_server_config",
        "imagenext_server_user",
    ] {
        if let Some(prev) = sysrc_get(host, var) {
            let v = var.to_string();
            let (sys, sys2) = (host.sys.clone(), host.sys.clone());
            steps.push(
                Step::new(format!("run sysrc -x {var}"), move || sys.run("sysrc", &["-x", &v])).undo({
                    let set = format!("{var}={prev}");
                    move || {
                        let _ = sys2.run("sysrc", &[&set]);
                    }
                }),
            );
        }
    }
    let backup = existing.clone();
    let script2 = script.clone();
    steps.push(
        Step::new(format!("remove {SCRIPT}"), move || {
            std::fs::remove_file(&script).map_err(|e| format!("{SCRIPT}: {e}"))
        })
        .undo(move || {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::write(&script2, backup);
            let _ = std::fs::set_permissions(&script2, std::fs::Permissions::from_mode(0o555));
        }),
    );
    let root = host.sys.is_root();
    Planned::Change(Change {
        steps,
        wont: vec!["It will leave server.toml, the cache and the state directory in place.".into()],
        checks: Box::new(move || {
            vec![
                Check::from(root, "running as root", "not running as root", "run it as root"),
                Check::ok(format!("{SCRIPT} was written by service install")),
            ]
        }),
        done: "Done. The service is removed.".into(),
    })
}
