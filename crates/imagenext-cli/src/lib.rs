//! Shared pieces of the command-line programs `imagenext-batch` and
//! `imagenext-watch`: loading the settings, the web server rules (`gen`),
//! `check`, `status`, `explain`, the flow of commands that change the system
//! (plan, `Proceed? [y/N]`, checks, act), and the output formatting.
//!
//! The manual is the specification: `docs/en/batch/cli.md`, `docs/en/watch/cli.md`,
//! `docs/en/guide/serve-*.md`, `docs/en/reference/system-changes.md`.

pub mod access;
pub mod check;
pub mod explain;
pub mod fmt;
pub mod gen;
pub mod lastrun;
pub mod load;
pub mod out;
pub mod reset;
pub mod status;
pub mod system;
pub mod token;
pub mod version;

pub use out::Out;

/// The program a piece of output is for: names in headers, hints and units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Program {
    Batch,
    Watch,
}

impl Program {
    pub fn name(self) -> &'static str {
        match self {
            Program::Batch => "imagenext-batch",
            Program::Watch => "imagenext-watch",
        }
    }

    pub fn exe_name(self) -> String {
        if cfg!(windows) {
            format!("{}.exe", self.name())
        } else {
            self.name().to_string()
        }
    }
}

/// The package version of the calling program is passed in by the binaries
/// (`env!("CARGO_PKG_VERSION")` of their own crate).
pub type PackageVersion = &'static str;
