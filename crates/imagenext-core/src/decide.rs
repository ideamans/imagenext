//! The serve decision: given a request for an original, what should the
//! server send? No I/O of its own beyond `stat`, so every adapter (the
//! server, the Apache and nginx modules) reaches the same answer, and the host
//! server keeps doing the actual sending (sendfile, Range, ETag, HTTP/2...).
//!
//! Files first, records on top:
//!
//! * **Files** (always): a variant or a mark is fresh while its modification
//!   time equals the original's. Two or three `stat`s.
//! * **Records** (when given and `records = "auto"`): a record that
//!   matches the original's full fingerprint decides with one lookup and no
//!   `stat` of the variant. A record that does not match means "changed". No
//!   record, or an error, falls back to the files.
//!
//! Every wanted format is either known (a current variant or mark, or an outcome in a
//! matching record) or not. Anything not known asks for a conversion after the
//! response, even while an existing variant of another format is served
//! (`policy = "smallest"` with only the WebP made so far). A cache built with
//! other conversion settings ([`Decider::with_stale`], `config.stale`) knows
//! nothing: what exists is still served (they are valid images) and every
//! request asks for a conversion, whose converter resets the cache first.
//!
//! A record can be wrong (LMDB has no checksums), so a [`Action::Variant`]
//! carries the original's [`FileStat`]: the adapter checks the variant it
//! opened with [`variant_is_current`] (an `fstat`, free since the file is
//! opened anyway) and sends the original instead when it fails.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use crate::accept::Accepts;
use crate::config::{CacheClass, Config, Records};

use crate::fingerprint::FileStat;
use crate::layout::{PathError, RelPath};
use crate::meta::{MetaRead, Outcome, Record};
use crate::scope::Scope;
use crate::Format;

/// What to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Send this variant instead of the original, with `Content-Type` of
    /// `format` and `Vary: Accept`, after checking it with
    /// [`variant_is_current`] against `original`. `convert`: convert the
    /// original after the response as well (another wanted format is not
    /// known yet, or the cache was built with other settings); the variant
    /// then gets the short cache, so the client comes back for the result.
    Variant {
        path: PathBuf,
        format: Format,
        original: FileStat,
        convert: bool,
    },
    /// Send the original. `convert`: convert it after the response.
    /// `vary`: send `Vary: Accept` (another client may get a variant).
    Original { convert: bool, vary: bool },
    /// Not ours (not an image, excluded, inside the cache): handle normally.
    Pass,
    /// The original does not exist.
    NotFound,
    /// The path is malformed or tries to leave the root.
    BadPath(PathError),
}

impl Action {
    /// Which `Cache-Control` duration the response gets ([`Config::cache_control`]).
    /// `None` for responses image/next does not own.
    pub fn cache_class(&self) -> Option<CacheClass> {
        match self {
            Action::Variant { convert: true, .. } => Some(CacheClass::Short),
            Action::Variant { convert: false, .. } => Some(CacheClass::Long),
            Action::Original { convert: true, .. } => Some(CacheClass::Short),
            Action::Original { convert: false, .. } => Some(CacheClass::Long),
            _ => None,
        }
    }

    /// True when the conversion of the original should start after the response.
    pub fn converts(&self) -> bool {
        matches!(
            self,
            Action::Variant { convert: true, .. } | Action::Original { convert: true, .. }
        )
    }

    /// The fallback when a chosen variant turns out not to be current.
    pub fn stale_variant() -> Action {
        Action::Original {
            convert: true,
            vary: true,
        }
    }
}

/// True when the variant the adapter opened still belongs to the original
/// (same modification time). Use the `fstat` of the opened file.
pub fn variant_is_current(opened: &FileStat, original: &FileStat) -> bool {
    opened.same_time(original)
}

/// `stat` access, abstracted for tests.
pub trait Stat {
    fn stat(&self, path: &Path) -> Option<FileStat>;
}

/// The real file system.
pub struct Fs;

impl Stat for Fs {
    fn stat(&self, path: &Path) -> Option<FileStat> {
        FileStat::of(path)
    }
}

/// Decides for one configuration. Build it once per process.
pub struct Decider<'a, M: MetaRead, S: Stat> {
    config: &'a Config,
    meta: Option<&'a M>,
    fs: &'a S,
    scope: Cow<'a, Scope>,
    stale: bool,
}

impl<'a, M: MetaRead, S: Stat> Decider<'a, M, S> {
    /// `meta` is `None` when the records are not used (none yet, `records =
    /// "off"`, or they could not be opened).
    pub fn new(config: &'a Config, meta: Option<&'a M>, fs: &'a S) -> Self {
        let meta = meta.filter(|_| config.records == Records::Auto);
        Decider {
            config,
            meta,
            fs,
            scope: Cow::Owned(Scope::new(config)),
            stale: false,
        }
    }

    /// Like [`new`](Self::new), with a [`Scope`] built once: long-lived adapters
    /// (the modules) decide many requests per configuration and should not
    /// compile the `exclude` globs every time.
    pub fn with_scope(config: &'a Config, meta: Option<&'a M>, fs: &'a S, scope: &'a Scope) -> Self {
        let meta = meta.filter(|_| config.records == Records::Auto);
        Decider {
            config,
            meta,
            fs,
            scope: Cow::Borrowed(scope),
            stale: false,
        }
    }

    /// The cache was built with other conversion settings (`config.stale`;
    /// [`crate::settings::StaleWatch`] tells it cheaply): existing variants are
    /// still served, and every request in scope asks for a conversion, whose
    /// converter resets the cache before converting.
    pub fn with_stale(mut self, stale: bool) -> Self {
        self.stale = stale;
        self
    }

    /// Sets what [`with_stale`](Self::with_stale) sets, for a decider kept across requests.
    pub fn set_stale(&mut self, stale: bool) {
        self.stale = stale;
    }

    /// True when `rel` is something we convert.
    pub fn is_candidate(&self, rel: &RelPath) -> bool {
        self.scope.contains(rel)
    }

    /// For a request URL path (the server). The query string is ignored.
    pub fn decide_url(&self, url_path: &str, accept: Option<&str>) -> Action {
        match RelPath::from_url_path(url_path) {
            Ok(rel) => self.decide(&rel, accept),
            Err(e) => Action::BadPath(e),
        }
    }

    /// For a file the host server mapped the request to (Apache / nginx).
    pub fn decide_file(&self, file: &Path, accept: Option<&str>) -> Action {
        match RelPath::from_file(&self.config.root, file) {
            Ok(rel) => self.decide(&rel, accept),
            Err(PathError::OutsideRoot) => Action::Pass,
            Err(e) => Action::BadPath(e),
        }
    }

    pub fn decide(&self, rel: &RelPath, accept: Option<&str>) -> Action {
        self.decide_reporting(rel, accept).0
    }

    /// Like [`decide`](Self::decide), but also returns a record store error
    /// that made it fall back to the files. The fallback is safe and the
    /// error never reaches the client; adapters should log it (`store.error`).
    pub fn decide_reporting(&self, rel: &RelPath, accept: Option<&str>) -> (Action, Option<crate::Error>) {
        if !self.is_candidate(rel) {
            return (Action::Pass, None);
        }
        let Some(original) = self.fs.stat(&rel.source_path(&self.config.root)) else {
            return (Action::NotFound, None);
        };
        let accepts = Accepts::parse(accept);
        let (record, error) = match self.meta.map(|m| m.get(rel)) {
            None => (None, None),
            Some(Ok(r)) => (r, None),
            Some(Err(e)) => (None, Some(e)),
        };
        let action = match record {
            Some(r) if original.matches(&r.source, self.config.compare_inode) => {
                self.with_record(rel, &r, original, accepts)
            }
            // Same time, other size or inode: replaced in a way only the
            // records can see.
            Some(r) if original.same_time(&r.source) => Action::stale_variant(),
            // The record describes an original of another time: the files decide.
            // A converter that could not write its record (the store failed for
            // it) still left a variant or mark with the current time; without one
            // the files say "convert" anyway. Without this, such a record would
            // send the original and start a converter on every request.
            Some(_) | None => self.with_files(rel, original, accepts),
        };
        (action, error)
    }

    /// Checks a chosen variant by `stat` (for adapters that do not hold an
    /// open file; the others use [`variant_is_current`] on their `fstat`).
    pub fn verified(&self, action: Action) -> Action {
        match &action {
            Action::Variant { path, original, .. } => match self.fs.stat(path) {
                Some(v) if variant_is_current(&v, original) => action,
                _ => Action::stale_variant(),
            },
            _ => action,
        }
    }

    fn pick(&self) -> Pick {
        let mut pick = Pick::default();
        if self.stale {
            // Nothing in a cache built with other settings is known.
            pick.unknown();
        }
        pick
    }

    fn with_record(&self, rel: &RelPath, record: &Record, original: FileStat, accepts: Accepts) -> Action {
        let mut pick = self.pick();
        for &f in self.config.wanted_formats() {
            match record.outcome(f) {
                // The policy gained a format since: convert again.
                None => pick.unknown(),
                Some(Outcome::Adopted { size }) => pick.adopted(f, *size, accepts),
                Some(_) => {}
            }
        }
        pick.finish(rel, &self.config.cache_dir, original)
    }

    fn with_files(&self, rel: &RelPath, original: FileStat, accepts: Accepts) -> Action {
        let cache = &self.config.cache_dir;
        let mut pick = self.pick();
        for &f in self.config.wanted_formats() {
            match self.fs.stat(&rel.variant_path(cache, f)) {
                Some(v) if v.same_time(&original) => pick.adopted(f, v.size, accepts),
                _ => match self.fs.stat(&rel.mark_path(cache, f)) {
                    Some(m) if m.same_time(&original) => {}
                    // Neither a current variant nor a current mark.
                    _ => pick.unknown(),
                },
            }
        }
        pick.finish(rel, cache, original)
    }
}

/// Collects the outcomes of the wanted formats.
#[derive(Default)]
struct Pick {
    convert: bool,
    may_vary: bool,
    best: Option<(u64, Format)>,
}

impl Pick {
    fn unknown(&mut self) {
        self.convert = true;
        self.may_vary = true;
    }

    fn adopted(&mut self, f: Format, size: u64, accepts: Accepts) {
        self.may_vary = true;
        if accepts.accepts(f) && self.best.is_none_or(|(b, _)| size < b) {
            self.best = Some((size, f));
        }
    }

    fn finish(self, rel: &RelPath, cache: &Path, original: FileStat) -> Action {
        match self.best {
            // Served even when another format is not known yet: it is current.
            Some((_, format)) => Action::Variant {
                path: rel.variant_path(cache, format),
                format,
                original,
                convert: self.convert,
            },
            None => Action::Original {
                convert: self.convert,
                vary: self.may_vary,
            },
        }
    }
}
