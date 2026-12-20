//! Where results go: stdout for results (`--json` for machines), stderr for
//! errors and hints. `--quiet` keeps only errors.

use serde_json::Value;

#[derive(Debug, Clone, Copy, Default)]
pub struct Out {
    pub json: bool,
    pub quiet: bool,
}

impl Out {
    pub fn new(json: bool, quiet: bool) -> Out {
        Out { json, quiet }
    }

    /// A result line for people (not printed with `--json` or `--quiet`).
    pub fn line(&self, s: impl AsRef<str>) {
        if !self.json && !self.quiet {
            println!("{}", s.as_ref());
        }
    }

    /// A result line for people that `--quiet` keeps (warnings that matter).
    pub fn always(&self, s: impl AsRef<str>) {
        if !self.json {
            println!("{}", s.as_ref());
        }
    }

    /// The JSON result (only with `--json`).
    pub fn json(&self, v: &Value) {
        if self.json {
            println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
        }
    }

    /// A warning on stderr (kept unless `--quiet`).
    pub fn warn(&self, s: impl AsRef<str>) {
        if !self.quiet {
            eprintln!("warning: {}", s.as_ref());
        }
    }

    /// An error on stderr; with `--json` also `{"error": …}` on stdout.
    /// Returns `code` for `return out.fail(…)`.
    pub fn fail(&self, code: i32, s: impl AsRef<str>) -> i32 {
        eprintln!("error: {}", s.as_ref());
        if self.json {
            println!("{}", serde_json::json!({"error": s.as_ref(), "exit_code": code}));
        }
        code
    }
}
