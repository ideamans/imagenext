//! `<state_dir>/last-run.json`: when the last `imagenext-batch run` or
//! `imagenext-watch` inventory finished and what it did, for `status`.

use std::time::{Duration, SystemTime};

use imagenext_core::perms::{write_atomic, AtomicWrite, Perms};
use imagenext_core::Config;
use imagenext_worker::Summary;
use serde_json::{json, Value};

pub const FILE_NAME: &str = "last-run.json";

pub fn write(config: &Config, program: &str, trigger: &str, s: &Summary, took: Duration) {
    let v = json!({
        "finished": imagenext_core::log::rfc3339(SystemTime::now()),
        "program": program,
        "trigger": trigger,
        "converted": s.converted,
        "fresh": s.fresh,
        "adopted": s.adopted,
        "rejected": s.rejected,
        "unsupported": s.unsupported,
        "failed": s.failed,
        "pruned": s.pruned,
        "bytes_before": s.bytes_before,
        "bytes_after": s.bytes_after,
        "incomplete": s.incomplete,
        "disk_low": s.disk_low,
        "errors": s.errors.len(),
        "ms": took.as_millis() as u64,
    });
    let Ok(perms) = Perms::state(config) else { return };
    let text = serde_json::to_string_pretty(&v).unwrap_or_default() + "\n";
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

pub fn read(config: &Config) -> Option<Value> {
    let text = std::fs::read_to_string(config.state_dir.join(FILE_NAME)).ok()?;
    serde_json::from_str(&text).ok()
}
