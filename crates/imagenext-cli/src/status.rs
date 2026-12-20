//! `status`: counts and savings, unconverted originals, free space, whether
//! conversions are suspended, whether a reset is needed, the last run.

use std::path::Path;

use imagenext_core::disk::DiskGuard;
use imagenext_core::{settings, Config, Error, FileStat, MetaStore, RelPath, Scope};
use serde_json::{json, Value};

use crate::fmt::{bytes, count, saving};
use crate::{lastrun, Out, Program};

/// Originals in scope whose wanted formats do not all have a current
/// variant or mark (from the files).
pub fn unconverted(config: &Config) -> (u64, u64) {
    let scope = Scope::new(config);
    let mut total = 0;
    let mut missing = 0;
    walk(config, &scope, &config.root, "", &mut |rel, st| {
        total += 1;
        let fresh = config.wanted_formats().iter().all(|&f| {
            [
                rel.variant_path(&config.cache_dir, f),
                rel.mark_path(&config.cache_dir, f),
            ]
            .iter()
            .any(|p| FileStat::of(p).is_some_and(|s| s.same_time(st)))
        });
        if !fresh {
            missing += 1;
        }
    });
    (total, missing)
}

/// Calls `f` for every original in scope.
#[allow(clippy::only_used_in_recursion)]
pub fn walk(config: &Config, scope: &Scope, dir: &Path, rel_dir: &str, f: &mut dyn FnMut(&RelPath, &FileStat)) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let Some(name) = e.file_name().to_str().map(String::from) else {
            continue;
        };
        let rel = if rel_dir.is_empty() {
            name.clone()
        } else {
            format!("{rel_dir}/{name}")
        };
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            if !scope.skips_dir(&rel) {
                walk(config, scope, &e.path(), &rel, f);
            }
        } else if let Ok(r) = RelPath::parse(&rel) {
            if scope.contains(&r) {
                if let Some(st) = FileStat::of(&e.path()) {
                    f(&r, &st);
                }
            }
        }
    }
}

pub fn run(out: &Out, program: Program, config: &Config) -> i32 {
    run_with(out, program, config, None)
}

/// [`run`] with one more key in the JSON result (watch: `watcher`).
pub fn run_with(out: &Out, program: Program, config: &Config, extra: Option<(&str, Value)>) -> i32 {
    let reset_reason = match settings::check(config) {
        Ok(s) => s.stale_reason(),
        Err(e @ (Error::StateMismatch { .. } | Error::CacheLayout { .. })) => {
            return out.fail(e.exit_code(), e.to_string());
        }
        Err(e) => return out.fail(e.exit_code(), e.to_string()),
    };
    let meta = if config.uses_records() {
        MetaStore::open_ro(config).ok().flatten()
    } else {
        None
    };
    let stats = match imagenext_worker::stats(config, meta.as_ref()) {
        Ok(s) => s,
        Err(_) => match imagenext_worker::stats(config, None) {
            Ok(s) => s,
            Err(e) => return out.fail(e.exit_code(), e.to_string()),
        },
    };
    let (total, missing) = unconverted(config);
    let guard = DiskGuard::new(config);
    let free = guard.free();
    let suspended = config.min_free.0 > 0 && free.is_some_and(|f| f < config.min_free.0);
    let last = lastrun::read(config);
    let mut result = json!({
        "root": config.root,
        "cache_dir": config.cache_dir,
        "state_dir": config.state_dir,
        "policy": crate::gen::policy_name(config),
        "originals": total,
        "converted": stats.originals,
        "unconverted": missing,
        "adopted": stats.adopted,
        "rejected": stats.rejected,
        "unsupported": stats.unsupported,
        "failed": stats.failed,
        "bytes_before": stats.bytes_before,
        "bytes_after": stats.bytes_after,
        "from_records": stats.from_records,
        "free_bytes": free,
        "min_free_bytes": config.min_free.0,
        "suspended": suspended,
        "reset_needed": reset_reason.is_some(),
        "reset_reason": reset_reason,
        "last_run": last.clone().unwrap_or(Value::Null),
    });
    if let Some((k, v)) = extra {
        result[k] = v;
    }
    out.json(&result);
    out.line(format!("{} originals", count(total)));
    if stats.from_records {
        out.line(format!(
            "  adopted {}   rejected {}   unsupported {}   failed {}",
            count(stats.adopted),
            count(stats.rejected),
            count(stats.unsupported),
            count(stats.failed)
        ));
    } else {
        out.line(format!(
            "  adopted {}   not adopted {} (rejected, unsupported or failed; records are off)",
            count(stats.adopted),
            count(stats.rejected)
        ));
    }
    out.line(format!("  {}", saving(stats.bytes_before, stats.bytes_after)));
    if missing > 0 {
        let when = match program {
            Program::Batch => "the next run converts them",
            Program::Watch => "converted as they change, or by the next inventory",
        };
        out.line(format!("  unconverted {} ({when})", count(missing)));
    }
    match free {
        Some(f) => out.line(format!("free space {} (min_free {})", bytes(f), config.min_free)),
        None => out.line(format!("free space unknown (min_free {})", config.min_free)),
    }
    if suspended {
        out.line("conversions are suspended: free space is below min_free (disk.low); originals are served");
    }
    if let Some(l) = &last {
        let what = match program {
            Program::Batch => "last run",
            Program::Watch => "last inventory",
        };
        out.line(format!(
            "{what} {} ({}, {} converted{})",
            l["finished"]
                .as_str()
                .unwrap_or("?")
                .replace('T', " ")
                .replace('Z', " UTC"),
            l["trigger"].as_str().unwrap_or("?"),
            l["converted"].as_u64().unwrap_or(0),
            if l["incomplete"].as_bool() == Some(true) {
                ", stopped at --max-time"
            } else {
                ""
            }
        ));
    }
    if let Some(r) = reset_reason {
        match program {
            Program::Batch => out.line(format!("reset needed: {r}")),
            Program::Watch => {
                out.line("the cache was built with other conversion settings: restart imagenext-watch to rebuild it")
            }
        }
    }
    0
}
