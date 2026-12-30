//! # imagenext-core
//!
//! What every image/next form shares, without the codec (so the Apache and
//! nginx modules stay small):
//!
//! | Module | |
//! |---|---|
//! | [`config`] | the flat settings, forms, per-form and per-OS defaults, module directives |
//! | [`effective`] | `<state_dir>/effective.toml`, the settings in effect |
//! | [`platform`] | per-OS directories, the site name |
//! | [`duration`], [`size`] | `"5s"`, `"1h30m"`; `"1GB"`; modes `"0644"` |
//! | [`layout`] | original -> variant and mark paths, record keys |
//! | [`fingerprint`] | "is this still the same original?" (files first, records on top) |
//! | [`meta`] | the optional LMDB record store (`<state_dir>/records`) |
//! | [`settings`] | `<state_dir>/settings`: layout, conversion hash, cache directory |
//! | [`accept`] | which formats a client accepts |
//! | [`decide`] | what to send for a request |
//! | [`lock`], [`slots`] | optimistic locks with heartbeat; at most `jobs` conversions at once |
//! | [`perms`] | modes, groups, atomic writes, free space |
//! | [`disk`] | `min_free` |
//! | [`prepare`] | creating a site's directories and handing them over |
//! | [`log`] | the shared events, text / JSON Lines, rotation, folding |
//! | [`scope`] | which originals are converted |
//! | [`fsinfo`] | refuse network file systems |

pub mod accept;
pub mod attempts;
pub mod config;
pub mod decide;
pub mod disk;
pub mod duration;
pub mod effective;
mod error;
pub mod fingerprint;
pub mod fsinfo;
pub mod layout;
pub mod lock;
pub mod log;
pub mod meta;
pub mod perms;
pub mod platform;
pub mod prepare;
#[cfg(unix)]
pub mod safefs;
pub mod scope;
pub mod settings;
pub mod size;
pub mod slots;

pub use accept::Accepts;
pub use config::{CacheClass, Config, Form, Input, Policy, Records};
pub use decide::{Action, Decider, Fs, Stat};
pub use duration::Seconds;
pub use error::{exit, Error, Result};
pub use fingerprint::FileStat;
pub use layout::{PathError, RelPath};
pub use log::{Event, Logger};
pub use meta::{MetaRead, MetaStore, Outcome, Record};
pub use platform::Platform;
pub use scope::Scope;
pub use size::{Mode, Size};

/// Version of this crate, for `version` output ("core").
pub const CORE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// An output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Format {
    Webp,
    Avif,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Webp => "webp",
            Format::Avif => "avif",
        }
    }

    pub fn content_type(self) -> &'static str {
        match self {
            Format::Webp => "image/webp",
            Format::Avif => "image/avif",
        }
    }
}
