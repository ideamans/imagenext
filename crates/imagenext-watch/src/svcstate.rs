//! `<state_dir>/watch.json`: when the watcher started (the last few starts)
//! and how it last stopped, so that `status` can tell a running watcher from
//! a stopped one and from one the service manager keeps restarting.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use imagenext_core::perms::{write_atomic, AtomicWrite, Perms};
use imagenext_core::Config;
use serde_json::{json, Value};

pub const FILE_NAME: &str = "watch.json";
/// Starts kept in the file.
const KEEP: usize = 10;
/// Starts within this window count as restarts.
pub const WINDOW: Duration = Duration::from_secs(600);

fn now_secs(now: SystemTime) -> u64 {
    now.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn read(config: &Config) -> Option<Value> {
    let text = std::fs::read_to_string(config.state_dir.join(FILE_NAME)).ok()?;
    serde_json::from_str(&text).ok()
}

fn write(config: &Config, v: &Value) {
    let Ok(perms) = Perms::state(config) else { return };
    let text = serde_json::to_string_pretty(v).unwrap_or_default() + "\n";
    let _ = write_atomic(
        &config.state_dir.join(FILE_NAME),
        AtomicWrite {
            bytes: text.as_bytes(),
            perms,
            modified: None,
            on_retry: None,
        },
    );
}

/// Records a start (best effort: the state directory may be what failed).
pub fn started(config: &Config, now: SystemTime) {
    let mut v = read(config).unwrap_or_else(|| json!({}));
    let mut starts: Vec<u64> = v["starts"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default();
    starts.push(now_secs(now));
    if starts.len() > KEEP {
        starts.drain(..starts.len() - KEEP);
    }
    v["starts"] = json!(starts);
    v["pid"] = json!(std::process::id());
    v["started"] = json!(imagenext_core::log::rfc3339(now));
    v["stopped"] = Value::Null;
    write(config, &v);
}

/// Records how the watcher stopped: exit code and, on failure, the error.
pub fn stopped(config: &Config, code: i32, error: Option<&str>, now: SystemTime) {
    let mut v = read(config).unwrap_or_else(|| json!({}));
    v["stopped"] = json!({
        "at": imagenext_core::log::rfc3339(now),
        "exit_code": code,
        "error": error,
    });
    write(config, &v);
}

/// What `status` says about the watcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub running: bool,
    pub pid: Option<u32>,
    pub since: Option<String>,
    /// Starts within [`WINDOW`].
    pub recent_starts: usize,
    /// "2026-12-16T08:00:00Z, exit code 1: …" of the last stop with an error.
    pub last_failure: Option<String>,
}

impl Report {
    /// From `watch.json` and whether a live process holds `worker.lock`
    /// (`holder_pid`).
    pub fn new(file: Option<&Value>, holder_pid: Option<u32>, now: SystemTime) -> Report {
        let file_pid = file.and_then(|v| v["pid"].as_u64()).map(|p| p as u32);
        let stopped = file.map(|v| &v["stopped"]).filter(|s| !s.is_null());
        // A batch run also holds the lock: running = the watcher's own pid holds it.
        let running = holder_pid.is_some() && holder_pid == file_pid && stopped.is_none();
        let n = now_secs(now);
        let recent_starts = file
            .and_then(|v| v["starts"].as_array())
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_u64)
                    .filter(|&t| n.saturating_sub(t) <= WINDOW.as_secs())
                    .count()
            })
            .unwrap_or(0);
        let failure = |s: &Value| {
            let code = s["exit_code"].as_i64().unwrap_or(0);
            (code != 0).then(|| {
                format!(
                    "{}, exit code {code}{}",
                    s["at"].as_str().unwrap_or("?"),
                    s["error"].as_str().map(|e| format!(": {e}")).unwrap_or_default()
                )
            })
        };
        let last_failure = stopped.and_then(failure).or_else(|| {
            file.and_then(|v| v["last_failure"].as_object())
                .and_then(|o| failure(&Value::Object(o.clone())))
        });
        Report {
            running,
            pid: running.then_some(file_pid).flatten(),
            since: if running {
                file.and_then(|v| v["started"].as_str()).map(String::from)
            } else {
                None
            },
            recent_starts,
            last_failure,
        }
    }

    /// Restarted by the service manager: more than two starts in the window.
    pub fn restarting(&self) -> bool {
        self.recent_starts > 2
    }

    pub fn json(&self) -> Value {
        json!({
            "running": self.running,
            "pid": self.pid,
            "since": self.since,
            "starts_last_10_minutes": self.recent_starts,
            "restarting": self.restarting(),
            "last_failure": self.last_failure,
        })
    }

    pub fn lines(&self) -> Vec<String> {
        let mut v = Vec::new();
        let human = |s: &str| s.replace('T', " ").replace('Z', " UTC");
        if self.running {
            v.push(format!(
                "the watcher is running (pid {}, since {})",
                self.pid.map(|p| p.to_string()).unwrap_or_else(|| "?".into()),
                self.since.as_deref().map(human).unwrap_or_else(|| "?".into())
            ));
        } else {
            v.push("the watcher is not running".to_string());
        }
        if self.restarting() {
            v.push(format!(
                "  it started {} times in the last 10 minutes: the service keeps failing and restarting",
                self.recent_starts
            ));
        }
        if let Some(f) = &self.last_failure {
            if !self.running || self.restarting() {
                v.push(format!("  last failure: {}", human(f)));
            }
        }
        v
    }
}

/// Keeps the last failing stop when a later start succeeds, for `status`.
pub fn remember_failure(config: &Config) {
    let Some(mut v) = read(config) else { return };
    let s = v["stopped"].clone();
    if s["exit_code"].as_i64().is_some_and(|c| c != 0) {
        v["last_failure"] = s;
        write(config, &v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(s)
    }

    #[test]
    fn running_stopped_restarting() {
        let now = at(10_000);
        let file = json!({"pid": 42, "started": "2026-12-16T08:00:00Z", "starts": [9_990], "stopped": null});
        let r = Report::new(Some(&file), Some(42), now);
        assert!(r.running && !r.restarting());
        assert!(r.lines()[0].contains("running (pid 42"));
        // A batch run holds the lock: not the watcher.
        assert!(!Report::new(Some(&file), Some(7), now).running);
        let file = json!({"pid": 42, "starts": [9_500, 9_700, 9_900, 9_990],
            "stopped": {"at": "2026-12-16T08:01:00Z", "exit_code": 1, "error": "Permission denied"}});
        let r = Report::new(Some(&file), None, now);
        assert!(!r.running && r.restarting());
        let text = r.lines().join("\n");
        assert!(text.contains("not running") && text.contains("4 times") && text.contains("Permission denied"));
        assert_eq!(Report::new(None, None, now).lines(), vec!["the watcher is not running"]);
        // Old starts do not count.
        let file = json!({"pid": 1, "starts": [1, 2, 3], "stopped": {"at": "x", "exit_code": 0}});
        let r = Report::new(Some(&file), None, now);
        assert!(!r.restarting() && r.last_failure.is_none());
    }

    #[test]
    fn file_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("html");
        std::fs::create_dir_all(&root).unwrap();
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).unwrap();
        let c = Config::from_root(&root, None, Some(&state)).unwrap();
        started(&c, at(100));
        stopped(&c, 1, Some("boom"), at(101));
        remember_failure(&c);
        started(&c, at(102));
        let v = read(&c).unwrap();
        assert_eq!(v["starts"], json!([100, 102]));
        let r = Report::new(Some(&v), Some(std::process::id()), at(103));
        assert!(r.running && !r.restarting());
        assert!(r.last_failure.unwrap().contains("boom"));
    }
}
