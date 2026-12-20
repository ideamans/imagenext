//! `check`: the configuration, file systems and permissions, the cache
//! layout and settings, the records, free space, the lock; `--web-user`.

use imagenext_core::fsinfo::{self, FsKind};
use imagenext_core::prepare::StateChoice;
use imagenext_core::{exit, settings, Error, MetaStore};
use serde_json::json;

#[cfg(unix)]
use crate::access::group_name;
use crate::access::{can, existing, Account, Want};
use crate::fmt::{bytes, count};
use crate::load::Loaded;
use crate::{Out, Program};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub level: Level,
    pub text: String,
    pub hint: Option<String>,
}

impl Item {
    pub fn ok(t: impl Into<String>) -> Item {
        Item {
            level: Level::Ok,
            text: t.into(),
            hint: None,
        }
    }
    pub fn warn(t: impl Into<String>, hint: Option<String>) -> Item {
        Item {
            level: Level::Warn,
            text: t.into(),
            hint,
        }
    }
    pub fn fail(t: impl Into<String>, hint: Option<String>) -> Item {
        Item {
            level: Level::Fail,
            text: t.into(),
            hint,
        }
    }
}

fn fs_text(k: &FsKind) -> String {
    match k {
        FsKind::Local(n) => format!("local file system {n}"),
        FsKind::Network(n) => format!("network file system {n}"),
        FsKind::Unknown(n) => format!("file system {n}"),
    }
}

/// The checks both programs share.
pub fn common(program: Program, l: &Loaded, web_user: Option<&str>) -> Vec<Item> {
    let c = &l.config;
    let me = Account::current();
    let mut v = Vec::new();
    v.push(Item::ok(format!(
        "{} is valid (policy {}, jobs {}, records {})",
        l.describe(),
        crate::gen::policy_name(c),
        c.jobs,
        if c.uses_records() { "auto" } else { "off" }
    )));
    if c.form != imagenext_core::Form::Batch && c.form != imagenext_core::Form::Watch {
        v.push(Item::ok(format!(
            "the settings of the {} form ({})",
            c.form.name(),
            c.root.display()
        )));
    }
    // Root.
    v.push(match can(&me, &c.root, Want::Read) {
        Ok(()) if c.root.is_dir() => Item::ok(format!("root {} is readable", c.root.display())),
        Ok(()) => Item::fail(format!("root {} is not a directory", c.root.display()), None),
        Err(e) => Item::fail(
            e,
            Some(format!(
                "run it as the user that converts ({})",
                program_user_hint(program)
            )),
        ),
    });
    // Cache and state.
    let web = crate::load::default_web_user(&imagenext_core::Platform::current());
    for (dir, name) in [(&c.cache_dir, "cache_dir"), (&c.state_dir, "state_dir")] {
        let kind = fsinfo::filesystem(dir);
        if let FsKind::Network(_) = kind {
            v.push(Item::fail(
                format!("{name} {} is on a {}", dir.display(), fs_text(&kind)),
                Some("use a directory on a local file system".into()),
            ));
            continue;
        }
        let exists = dir.exists();
        v.push(match can(&me, dir, Want::Write) {
            Ok(()) => Item::ok(format!(
                "{name} {} is {} ({})",
                dir.display(),
                if exists {
                    "writable"
                } else {
                    "missing; it can be created"
                },
                fs_text(&kind)
            )),
            Err(e) => dir_problem(program, name, dir, exists, e, &web),
        });
    }
    if let Some(StateChoice::User { path, system }) = &l.state_choice {
        v.push(Item {
            level: Level::Ok,
            text: format!(
                "state_dir {} (the default {} cannot be created by {})",
                path.display(),
                system.display(),
                me.name
            ),
            hint: Some("set state_dir to choose another place".into()),
        });
    }
    // Settings and layout.
    match settings::check(c) {
        Ok(s) => {
            v.push(Item::ok(format!(
                "cache layout {} (this package: {})",
                settings::read(&c.state_dir)
                    .ok()
                    .flatten()
                    .map(|r| r.layout)
                    .unwrap_or_else(|| "none yet".into()),
                settings::LAYOUT_VERSION
            )));
            if let Some(why) = s.stale_reason() {
                v.push(match program {
                    Program::Batch => Item::warn(why, None),
                    Program::Watch => Item::warn(
                        "the cache was built with other conversion settings: imagenext-watch rebuilds it when it starts".to_string(),
                        None,
                    ),
                });
            }
        }
        Err(e @ Error::CacheLayout { .. }) => v.push(Item::fail(
            e.to_string(),
            Some(
                "upgrade this package to one that knows the layout, or reset the cache (imagenext-batch reset)".into(),
            ),
        )),
        Err(e @ Error::StateMismatch { .. }) => v.push(Item::fail(
            e.to_string(),
            Some("align cache_dir (or state_dir) with the other package on this site".into()),
        )),
        Err(e) => v.push(Item::fail(e.to_string(), None)),
    }
    // Records.
    if c.uses_records() {
        match MetaStore::open_ro(c) {
            Ok(Some(m)) => match m.len() {
                Ok(n) => v.push(Item::ok(format!("records: {} originals", count(n)))),
                Err(e) => v.push(Item::warn(
                    format!("records cannot be read: {e}; the files are used instead"),
                    Some(format!("{} reset rebuilds them", crate::Program::Batch.name())),
                )),
            },
            Ok(None) => v.push(Item::ok("records: none yet")),
            Err(e) => v.push(Item::warn(
                format!("records cannot be opened: {e}; the files are used instead"),
                Some("check the permissions of the state directory, or reset".into()),
            )),
        }
    }
    // Free space.
    let free = imagenext_core::perms::free_space(&existing(&c.cache_dir));
    match free {
        Some(f) if c.min_free.0 > 0 && f < c.min_free.0 => v.push(Item::warn(
            format!(
                "free space {} is below min_free {}: conversions are suspended",
                bytes(f),
                c.min_free
            ),
            None,
        )),
        Some(f) => v.push(Item::ok(format!("free space {} (min_free {})", bytes(f), c.min_free))),
        None => v.push(Item::warn("free space unknown", None)),
    }
    // Lock.
    let lp = imagenext_worker::worker_lock_path(c);
    match imagenext_core::lock::read_holder(&lp) {
        Some(h) if imagenext_core::lock::stale_reason(&lp, &h, std::time::SystemTime::now()).is_none() => {
            v.push(Item::ok(format!(
                "{} holds the lock (a run or imagenext-watch is working)",
                h.describe()
            )))
        }
        _ => v.push(Item::ok("no run holds the lock")),
    }
    // Modes and the web server's user.
    if cfg!(windows) {
        if c.group.is_some() {
            v.push(Item::warn(
                "group, file_mode and dir_mode are ignored on Windows (files inherit the directory's ACL)",
                None,
            ));
        }
    } else if let Some(w) = web_user {
        v.extend(web_user_checks(c, &me, w));
    }
    v
}

fn program_user_hint(program: Program) -> String {
    as_user(
        &crate::load::default_web_user(&imagenext_core::Platform::current()),
        &format!("{} check", program.name()),
    )
}

/// `cmd` run as `user`, as this system writes it.
pub fn as_user(user: &str, cmd: &str) -> String {
    if cfg!(target_os = "freebsd") {
        format!("su -m {user} -c '{cmd}'")
    } else {
        format!("sudo -u {user} {cmd}")
    }
}

/// `cmd` run as root, as this system writes it.
pub fn as_root(cmd: &str) -> String {
    if cfg!(target_os = "freebsd") {
        format!("{cmd} (as root)")
    } else if cfg!(windows) {
        format!("{cmd} (as Administrator)")
    } else {
        format!("sudo {cmd}")
    }
}

/// A cache or state directory this user cannot create or write. What the
/// service's `prepare` (watch) or a first run as root (batch) creates and
/// hands over is not a failure for watch and has a fix for the batch; a
/// directory of another user is.
fn dir_problem(program: Program, name: &str, dir: &std::path::Path, exists: bool, e: String, web: &str) -> Item {
    let owner = owner_of(dir);
    let prepared = !exists || owner == "root";
    match (program, prepared) {
        (Program::Watch, true) => Item::ok(format!(
            "{name} {} {} when the service starts (imagenext-watch prepare, as root)",
            dir.display(),
            if exists {
                format!("is root's; it is handed to {web}")
            } else {
                format!("will be created for {web}")
            }
        )),
        // Before the first run as root (batch/get-started): not broken yet,
        // but a run as this user fails until then.
        (Program::Batch, true) => Item::warn(
            format!(
                "{name} {} {} by the first run as root",
                dir.display(),
                if exists {
                    format!("is root's; it is handed to {web}")
                } else {
                    format!("will be created for {web}")
                }
            ),
            Some(format!(
                "{}: it creates the directories and hands them to {web} (another user: --user); \
                 until then a run as this user fails ({e})",
                as_root("imagenext-batch run")
            )),
        ),
        (_, false) => Item::fail(
            e,
            Some(format!(
                "run it as {owner}, who owns {} ({}), or fix the owner",
                existing(dir).display(),
                as_user(&owner, &format!("{} check", program.name()))
            )),
        ),
    }
}

#[cfg(unix)]
fn owner_of(p: &std::path::Path) -> String {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(existing(p))
        .ok()
        .and_then(|m| crate::access::user_name(m.uid()))
        .unwrap_or_else(|| "?".into())
}

#[cfg(not(unix))]
fn owner_of(_p: &std::path::Path) -> String {
    "LocalService".into()
}

/// `--web-user`: the converting user is in `group`, and the web server's
/// user can reach and read variants written with `group` / `file_mode` /
/// `dir_mode`.
#[cfg(unix)]
pub fn web_user_checks(c: &imagenext_core::Config, me: &Account, web: &str) -> Vec<Item> {
    use std::os::unix::fs::MetadataExt;
    let mut v = Vec::new();
    let w = match Account::lookup(web) {
        Ok(a) => a,
        Err(e) => return vec![Item::fail(e, None)],
    };
    let group = match &c.group {
        Some(g) => match imagenext_core::perms::resolve_group(g) {
            Ok(gid) => {
                if me.uid != 0 && !me.in_group(gid) {
                    v.push(Item::fail(
                        format!("{} (who converts) is not in group {g}", me.name),
                        Some(format!("sudo usermod -aG {g} {}", me.name)),
                    ));
                }
                gid
            }
            Err(e) => return vec![Item::fail(e.to_string(), None)],
        },
        None => {
            // Unset: the parent's group if setgid, otherwise the converting user's.
            let d = existing(&c.cache_dir);
            match std::fs::metadata(&d) {
                Ok(m) if m.mode() & 0o2000 != 0 => m.gid(),
                _ => me.gid,
            }
        }
    };
    let gname = group_name(group).unwrap_or_else(|| group.to_string());
    let fm = c.file_mode.0;
    let dm = c.dir_mode.0;
    let bits = |mode: u32| {
        if w.uid == me.uid {
            (mode >> 6) & 7
        } else if w.in_group(group) {
            (mode >> 3) & 7
        } else {
            mode & 7
        }
    };
    if w.uid != 0 && bits(fm) & 4 == 0 {
        v.push(Item::fail(
            format!(
                "{web} cannot read variants written as {:04o} by {} with group {gname}",
                fm, me.name
            ),
            Some(format!(
                "set group = \"{}\" (a group {web} is in), or file_mode = \"0644\"",
                group_name(w.gid).unwrap_or_default()
            )),
        ));
    } else if w.uid != 0 && bits(dm) & 1 == 0 {
        v.push(Item::fail(
            format!(
                "{web} cannot enter directories written as {:04o} with group {gname}",
                dm
            ),
            Some(format!(
                "set group = \"{}\", or dir_mode = \"0755\"",
                group_name(w.gid).unwrap_or_default()
            )),
        ));
    } else {
        // The way to the cache.
        match can(&w, &existing(&c.cache_dir), Want::Read) {
            Ok(()) => v.push(Item::ok(format!(
                "{web} can read the variants (owner {}, group {gname}, file_mode {:04o}, dir_mode {:04o})",
                me.name, fm, dm
            ))),
            Err(e) => v.push(Item::fail(e, None)),
        }
    }
    let _ = json!(null);
    v
}

#[cfg(not(unix))]
pub fn web_user_checks(_c: &imagenext_core::Config, _me: &Account, _web: &str) -> Vec<Item> {
    vec![]
}

/// Prints the items; returns 0, or 2 when any failed.
pub fn report(out: &Out, items: &[Item]) -> i32 {
    let fails = items.iter().filter(|i| i.level == Level::Fail).count();
    let warns = items.iter().filter(|i| i.level == Level::Warn).count();
    out.json(&json!({
        "ok": fails == 0,
        "checks": items.iter().map(|i| json!({
            "level": match i.level { Level::Ok => "ok", Level::Warn => "warn", Level::Fail => "fail" },
            "check": i.text,
            "hint": i.hint,
        })).collect::<Vec<_>>(),
    }));
    if !out.json {
        for i in items {
            if out.quiet && i.level == Level::Ok {
                continue;
            }
            let tag = match i.level {
                Level::Ok => "ok",
                Level::Warn => "warn",
                Level::Fail => "FAIL",
            };
            println!("  {tag:<5} {}", i.text);
            if let Some(h) = &i.hint {
                println!("        {h}");
            }
        }
        if fails > 0 {
            println!("{fails} problem{} found.", if fails == 1 { "" } else { "s" });
        } else if !out.quiet {
            println!(
                "All checks passed{}.",
                if warns > 0 {
                    format!(" ({warns} warning{})", if warns == 1 { "" } else { "s" })
                } else {
                    String::new()
                }
            );
        }
    }
    if fails > 0 {
        exit::CONFIG
    } else {
        exit::OK
    }
}
