//! `imagenext-batch reset`: remove the variants, marks and records, through
//! the plan / ask / check / act flow.

use imagenext_core::{exit, Config, Error, Logger};

use crate::access::{can, Account, Want};
use crate::fmt::count;
use crate::system::{self, Change, Check, Options, Step};
use crate::Out;

pub fn run(out: &Out, opts: Options, config: &Config, log: &Logger) -> i32 {
    let plan = match imagenext_worker::reset_plan(config) {
        Ok(p) => p,
        Err(e) => return out.fail(e.exit_code(), e.to_string()),
    };
    let mut steps = vec![Step::new(format!(
        "remove {} variants and {} marks under {}",
        count(plan.variants),
        count(plan.marks),
        config.cache_dir.display()
    ))];
    if !plan.state.is_empty() {
        let mut s = Step::new(format!(
            "remove the settings and records in {}",
            config.state_dir.display()
        ));
        for p in &plan.state {
            s = s.detail(p.display().to_string());
        }
        steps.push(s);
    }
    let cfg = config.clone();
    let checks = move || {
        let me = Account::current();
        let mut v = Vec::new();
        // The state directory is image/next's.
        let state_ok = plan.has_settings
            || std::fs::read_dir(&cfg.state_dir)
                .map(|mut d| {
                    d.next().is_none()
                        || cfg.state_dir.join("worker.lock").exists()
                        || cfg.state_dir.join("effective.toml").exists()
                })
                .unwrap_or(true);
        v.push(if state_ok {
            Check::ok(format!("{} is image/next's state directory", cfg.state_dir.display()))
        } else {
            Check::fail(
                format!("{} holds no image/next settings", cfg.state_dir.display()),
                Some("check state_dir in the configuration".into()),
            )
        });
        match imagenext_core::settings::check(&cfg) {
            Err(e @ Error::StateMismatch { .. }) => v.push(Check::fail(
                e.to_string(),
                Some("align cache_dir (or state_dir) with the package that made this state directory".into()),
            )),
            _ => v.push(Check::ok(format!(
                "{} belongs to {}",
                cfg.state_dir.display(),
                cfg.cache_dir.display()
            ))),
        }
        for (dir, name) in [(&cfg.cache_dir, "cache_dir"), (&cfg.state_dir, "state_dir")] {
            v.push(match can(&me, dir, Want::Write) {
                Ok(()) => Check::ok(format!("{name} {} is writable", dir.display())),
                Err(e) => Check::fail(
                    e,
                    Some(format!(
                        "run it as the user that converts (sudo -u {} …)",
                        owner_hint(dir)
                    )),
                ),
            });
        }
        let held = imagenext_worker::reset_plan(&cfg).ok().and_then(|p| p.locked_by);
        v.push(match held {
            None => Check::ok("no run and no imagenext-watch holds the lock"),
            Some(h) => {
                let mut c = Check::fail(
                    format!("{} holds the lock of this site", h.describe()),
                    Some("stop imagenext-watch, or wait for the run to finish".into()),
                );
                c.code = exit::LOCKED;
                c
            }
        });
        v
    };
    let cfg = config.clone();
    let log = log.clone();
    let act = move || -> Result<String, String> {
        match imagenext_worker::reset(&cfg, &log) {
            Ok(n) => Ok(format!(
                "Done. Removed {} variants and marks. Convert again with: imagenext-batch run",
                count(n)
            )),
            Err(e) => Err(e.to_string()),
        }
    };
    system::run(
        out,
        opts,
        Change {
            steps,
            will_not: vec!["It will not remove originals or other files, and will not convert again.".into()],
            checks: Box::new(checks),
            act: Box::new(act),
        },
    )
}

#[cfg(unix)]
fn owner_hint(dir: &std::path::Path) -> String {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(crate::access::existing(dir))
        .ok()
        .and_then(|m| crate::access::user_name(m.uid()))
        .unwrap_or_else(|| "www-data".into())
}

#[cfg(not(unix))]
fn owner_hint(_dir: &std::path::Path) -> String {
    "LocalService".into()
}
