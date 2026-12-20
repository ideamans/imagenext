//! `imagenext-watch check`: the shared checks, plus change notifications,
//! the watch limit (Linux) and the inventory schedule.

use imagenext_cli::check::{self, Item};
use imagenext_cli::load::Loaded;
use imagenext_cli::{fmt, Out, Program};
use imagenext_core::fsinfo::{self, FsKind};
use imagenext_core::Platform;

use crate::notifier::{directories, Skip};
use crate::schedule::Schedule;

pub fn run(out: &Out, l: &Loaded, web_user: Option<&str>, _platform: &Platform) -> i32 {
    if !out.json && !out.quiet {
        println!("Checking {}:", l.describe());
    }
    check::report(out, &items(l, web_user))
}

/// What `check` reports, in order.
fn items(l: &Loaded, web_user: Option<&str>) -> Vec<Item> {
    let c = &l.config;
    let mut items = Vec::new();
    #[cfg(target_os = "linux")]
    if let Some(u) = imagenext_core::platform::systemd_unit_user("imagenext-watch.service", std::path::Path::new("/")) {
        if imagenext_cli::load::user_exists(&u) {
            items.push(Item::ok(format!("the service runs as {u} (imagenext-watch.service)")));
        } else {
            let alt = ["www-data", "apache", "nginx", "http"]
                .into_iter()
                .find(|c| imagenext_cli::load::user_exists(c))
                .unwrap_or("nginx");
            items.push(Item::fail(
                format!("the service runs as {u} (User= of imagenext-watch.service), which does not exist here: it cannot start (217/USER)"),
                Some(format!(
                    "run it as the web server's user with a drop-in: sudo systemctl edit imagenext-watch, and add\n          \
                     [Service]\n          User={alt}\n          Group={alt}"
                )),
            ));
        }
    }
    items.extend(check::common(Program::Watch, l, web_user));
    match fsinfo::filesystem(&c.root) {
        FsKind::Network(k) => items.push(Item::warn(
            format!("root is on {k}: it sends no change notifications for changes made on other machines (watch.unsupported)"),
            Some("only the inventories convert; set inventory to a short interval such as \"1h\"".into()),
        )),
        FsKind::Local(k) => items.push(Item::ok(format!("root is on {k}, which sends change notifications ({})", backend()))),
        FsKind::Unknown(k) => items.push(Item::warn(format!("root is on {k}: notifications may not work; the inventories cover it"), None)),
    }
    let skip = Skip(vec![c.cache_dir.clone(), c.state_dir.clone()]);
    let dirs = directories(&c.root, &skip).len() as u64;
    if cfg!(target_os = "linux") {
        let limit = std::fs::read_to_string("/proc/sys/fs/inotify/max_user_watches")
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok());
        match limit {
            Some(lim) if dirs > lim => items.push(Item::warn(
                format!("{} directories to watch, more than the limit {} (fs.inotify.max_user_watches)", fmt::count(dirs), fmt::count(lim)),
                Some("echo 'fs.inotify.max_user_watches = 524288' | sudo tee /etc/sysctl.d/90-imagenext.conf && sudo sysctl --system".into()),
            )),
            Some(lim) => items.push(Item::ok(format!(
                "{} directories to watch (limit {}, shared by every program of this user)",
                fmt::count(dirs),
                fmt::count(lim)
            ))),
            None => items.push(Item::ok(format!("{} directories to watch", fmt::count(dirs)))),
        }
    } else if cfg!(target_os = "freebsd") {
        items.push(Item::ok(format!(
            "{} directories to watch (kqueue, directories only: an image rewritten in place waits for the next inventory)",
            fmt::count(dirs)
        )));
    }
    if let Some(w) = &c.watch {
        match Schedule::new(&w.inventory) {
            Ok(s) => items.push(Item::ok(format!(
                "inventory \"{}\": next at {} (and right after start); settle {}",
                w.inventory,
                chrono::DateTime::<chrono::Local>::from(s.next_wall()).format("%Y-%m-%d %H:%M %Z"),
                w.settle
            ))),
            Err(e) => items.push(Item::fail(e, None)),
        }
    }
    items
}

fn backend() -> &'static str {
    if cfg!(target_os = "linux") {
        "inotify"
    } else if cfg!(target_os = "freebsd") {
        "kqueue"
    } else if cfg!(windows) {
        "ReadDirectoryChangesW"
    } else {
        "FSEvents"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Site;
    use imagenext_cli::check::Level;

    #[test]
    fn reports_notifications_and_the_schedule() {
        let site = Site::new("");
        let mut l = site.loaded();
        let text = |items: &[Item]| {
            items
                .iter()
                .map(|i| format!("{:?} {}", i.level, i.text))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let items = items(&l, None);
        let t = text(&items);
        assert!(
            t.contains(&format!("which sends change notifications ({})", backend())),
            "{t}"
        );
        assert!(t.contains("inventory \"1h\": next at"), "{t}");
        assert!(t.contains("settle 0s") || t.contains("settle 0"), "{t}");
        if cfg!(target_os = "linux") || cfg!(target_os = "freebsd") {
            assert!(t.contains("directories to watch"), "{t}");
        }
        // The schedule comes last.
        assert!(items.last().unwrap().text.starts_with("inventory"));
        // A bad schedule (set past the parser) is a failure.
        l.config.watch.as_mut().unwrap().inventory = imagenext_core::config::Inventory::Cron("99 * * * *".into());
        let items = super::items(&l, None);
        assert_eq!(items.last().unwrap().level, Level::Fail);
        assert_eq!(
            run(&Out::new(true, true), &l, None, &Platform::current()),
            imagenext_core::exit::CONFIG
        );
    }
}
