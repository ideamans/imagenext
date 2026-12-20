use std::fmt;

/// Exit codes shared by the command-line programs (`batch/cli`, `watch/cli`,
/// `reference/system-changes`).
pub mod exit {
    /// Success, or nothing to do.
    pub const OK: i32 = 0;
    /// A runtime error (file system, database), or a step that failed after
    /// the checks passed (undone).
    pub const RUNTIME: i32 = 1;
    /// Invalid usage or configuration, `state.mismatch`, `cache.layout`.
    pub const CONFIG: i32 = 2;
    /// Another run or imagenext-watch holds the site's lock.
    pub const LOCKED: i32 = 3;
    /// `imagenext-batch run` stopped at `--max-time`.
    pub const INCOMPLETE: i32 = 4;
    /// A command that changes the system changed nothing (not confirmed, or a
    /// check failed).
    pub const NOT_CHANGED: i32 = 5;
}

/// Errors produced by imagenext-core and imagenext-worker.
#[derive(Debug)]
pub enum Error {
    /// The configuration is invalid; the message says which setting and why.
    Config(String),
    /// The cache or state is on a network file system.
    UnsupportedFileSystem(String),
    /// The record database (LMDB) failed.
    Meta(String),
    /// A file system operation failed.
    Io { path: String, source: std::io::Error },
    /// `<state_dir>/settings` belongs to another cache directory (`state.mismatch`).
    StateMismatch {
        state_dir: String,
        recorded: String,
        configured: String,
    },
    /// The cache has a layout this package does not know (`cache.layout`):
    /// serve originals, convert nothing.
    CacheLayout { state_dir: String, found: String },
    /// Another process holds the site's `worker.lock` (exit code 3).
    Locked { path: String, holder: String },
}

impl Error {
    pub(crate) fn io(path: impl AsRef<std::path::Path>, source: std::io::Error) -> Self {
        Error::Io {
            path: path.as_ref().display().to_string(),
            source,
        }
    }

    /// The exit code a command-line program uses for this error.
    pub fn exit_code(&self) -> i32 {
        match self {
            Error::Config(_)
            | Error::UnsupportedFileSystem(_)
            | Error::StateMismatch { .. }
            | Error::CacheLayout { .. } => exit::CONFIG,
            Error::Locked { .. } => exit::LOCKED,
            Error::Meta(_) | Error::Io { .. } => exit::RUNTIME,
        }
    }

    /// The log event for this error, where the logging page names one.
    pub fn event(&self) -> Option<&'static str> {
        use crate::log::events;
        match self {
            Error::StateMismatch { .. } => Some(events::STATE_MISMATCH),
            Error::CacheLayout { .. } => Some(events::CACHE_LAYOUT),
            Error::Meta(_) => Some(events::STORE_ERROR),
            Error::Io { .. } => Some(events::FS_ERROR),
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Config(m) => write!(f, "configuration: {m}"),
            Error::UnsupportedFileSystem(m) => write!(f, "unsupported file system: {m}"),
            Error::Meta(m) => write!(f, "record database: {m}"),
            Error::Io { path, source } => write!(f, "{path}: {source}"),
            Error::StateMismatch {
                state_dir,
                recorded,
                configured,
            } => write!(
                f,
                "the state directory {state_dir} belongs to the cache directory {recorded}, not {configured}: \
                 set cache_dir = \"{recorded}\", use the effective.toml of the package that made it, \
                 or choose another state_dir"
            ),
            Error::CacheLayout { state_dir, found } => write!(
                f,
                "the cache of {state_dir} has layout {found}, which this package does not know \
                 (it knows {}); originals are served and nothing is converted: upgrade this package, \
                 or run `imagenext-batch reset` with a package that knows it",
                crate::settings::LAYOUT_VERSION
            ),
            Error::Locked { path, holder } => write!(
                f,
                "another imagenext-batch run or imagenext-watch is working on this site ({holder}; {path})"
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<heed::Error> for Error {
    fn from(e: heed::Error) -> Self {
        Error::Meta(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_events_and_messages() {
        let io = Error::io(
            "/s/settings",
            std::io::Error::from(std::io::ErrorKind::PermissionDenied),
        );
        let cases: Vec<(Error, i32, Option<&str>, &str)> = vec![
            (Error::Config("x".into()), exit::CONFIG, None, "configuration: x"),
            (
                Error::UnsupportedFileSystem("nfs".into()),
                exit::CONFIG,
                None,
                "unsupported file system: nfs",
            ),
            (
                Error::Meta("m".into()),
                exit::RUNTIME,
                Some("store.error"),
                "record database: m",
            ),
            (io, exit::RUNTIME, Some("fs.error"), "/s/settings: "),
            (
                Error::StateMismatch {
                    state_dir: "/s".into(),
                    recorded: "/a".into(),
                    configured: "/b".into(),
                },
                exit::CONFIG,
                Some("state.mismatch"),
                "the state directory /s belongs to the cache directory /a, not /b",
            ),
            (
                Error::CacheLayout {
                    state_dir: "/s".into(),
                    found: "9".into(),
                },
                exit::CONFIG,
                Some("cache.layout"),
                "has layout 9",
            ),
            (
                Error::Locked {
                    path: "/s/worker.lock".into(),
                    holder: "pid 1 on h".into(),
                },
                exit::LOCKED,
                None,
                "(pid 1 on h; /s/worker.lock)",
            ),
        ];
        for (e, code, event, text) in cases {
            assert_eq!(e.exit_code(), code, "{e}");
            assert_eq!(e.event(), event, "{e}");
            assert!(e.to_string().contains(text), "{e}");
            assert_eq!(std::error::Error::source(&e).is_some(), matches!(e, Error::Io { .. }));
        }
        let from: Error = heed::Error::Io(std::io::Error::other("x")).into();
        assert!(matches!(from, Error::Meta(_)));
    }
}
