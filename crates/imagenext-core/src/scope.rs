//! Which originals image/next converts. Shared by the serve decision and the
//! worker so a file is either in scope everywhere or nowhere.

use std::path::PathBuf;

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

use crate::config::Config;
use crate::layout::RelPath;

/// Lower case beyond ASCII too when `fold` (globset's `case_insensitive` is ASCII only: `CAFÉ/` would pass `café/**`).
fn folded(s: &str, fold: bool) -> std::borrow::Cow<'_, str> {
    if fold && !s.is_ascii() {
        s.to_lowercase().into()
    } else {
        s.into()
    }
}

#[derive(Clone)]
pub struct Scope {
    extensions: Vec<String>,
    exclude: GlobSet,
    /// `exclude` ignores case.
    fold: bool,
    cache_in_root: Option<PathBuf>,
    state_in_root: Option<PathBuf>,
}

impl Scope {
    pub fn new(config: &Config) -> Scope {
        let mut b = GlobSetBuilder::new();
        // Windows and macOS file systems ignore case: `Private/a.jpg` opens `private/a.jpg`, so `exclude` must too.
        let fold = cfg!(any(windows, target_os = "macos"));
        for g in &config.exclude {
            if let Ok(g) = GlobBuilder::new(&folded(g, fold)).case_insensitive(fold).build() {
                b.add(g); // validated in Config::validate
            }
        }
        Scope {
            extensions: config.extensions.iter().map(|e| e.to_ascii_lowercase()).collect(),
            exclude: b.build().unwrap_or_else(|_| GlobSet::empty()),
            fold,
            cache_in_root: config.cache_within_root(),
            state_in_root: config.state_within_root(),
        }
    }

    /// True when `rel` is converted: a configured extension, not hidden (no
    /// segment starts with `.`), not inside the cache or state directory, not excluded.
    pub fn contains(&self, rel: &RelPath) -> bool {
        rel.extension()
            .is_some_and(|e| self.extensions.iter().any(|x| x.eq_ignore_ascii_case(e)))
            && !rel.as_str().split('/').any(|s| s.starts_with('.'))
            && !self.cache_in_root.as_deref().is_some_and(|c| rel.starts_with(c))
            && !self.state_in_root.as_deref().is_some_and(|c| rel.starts_with(c))
            && !self.exclude.is_match(folded(rel.as_str(), self.fold).as_ref())
    }

    /// True when a directory (relative to the root) must not be walked.
    pub fn skips_dir(&self, rel_dir: &str) -> bool {
        let d = std::path::Path::new(rel_dir);
        rel_dir.split('/').any(|s| s.starts_with('.'))
            || self.cache_in_root.as_deref().is_some_and(|c| d.starts_with(c))
            || self.state_in_root.as_deref().is_some_and(|c| d.starts_with(c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Form;
    use crate::platform::{Os, Platform};
    use std::path::Path;

    fn scope(form: Form, extra: &str) -> Scope {
        let text = format!("root = \"/r\"\n{extra}");
        Scope::new(&Config::parse(form, &text, Path::new("/"), &Platform::for_os(Os::Linux)).unwrap())
    }

    fn rel(s: &str) -> RelPath {
        RelPath::parse(s).unwrap()
    }

    #[test]
    fn what_is_converted() {
        let s = scope(
            Form::Batch,
            "exclude = [\"private/**\", \"*.min.png\"]\nextensions = [\"jpg\", \"PNG\"]\n",
        );
        assert!(s.contains(&rel("a.jpg")) && s.contains(&rel("a.JPG")) && s.contains(&rel("x/a.png")));
        assert!(!s.contains(&rel("a.gif")), "not configured");
        assert!(!s.contains(&rel("a")) && !s.contains(&rel(".jpg")), "no extension");
        assert!(
            !s.contains(&rel(".git/a.jpg")) && !s.contains(&rel("x/.a.jpg")),
            "hidden"
        );
        assert!(!s.contains(&rel("private/x/a.jpg")));
        // Case-sensitive where the file system is (Linux, FreeBSD); not on Windows and macOS, where
        // `Private/a.jpg` is the same file as `private/a.jpg`.
        assert_eq!(
            s.contains(&rel("Private/a.jpg")),
            !cfg!(any(windows, target_os = "macos")),
            "exclude follows the file system's case"
        );
        assert!(!s.contains(&rel("x/y/a.min.png")), "`*` crosses directories");
        // The cache in the root (batch default `<root>/imagenext`).
        assert!(!s.contains(&rel("imagenext/a.jpg")));
        assert!(s.contains(&rel("imagenext2/a.jpg")), "whole segments only");
    }

    #[test]
    fn directories_skipped_by_walks() {
        let s = scope(Form::Batch, "");
        assert!(s.skips_dir(".well-known") && s.skips_dir("a/.cache"));
        assert!(s.skips_dir("imagenext") && s.skips_dir("imagenext/x"));
        assert!(!s.skips_dir("images") && !s.skips_dir("imagenext2") && !s.skips_dir("a/imagenext"));
        // Excluded directories are still walked (a glob may match only some files).
        let s = scope(Form::Batch, "exclude = [\"private/**\"]\n");
        assert!(!s.skips_dir("private"));
        // PHP keeps the cache and the state in the root (`<root>/imagenext/{cache,.state}`).
        let php = Config::parse(
            Form::Php,
            &format!("admin_token_sha256 = \"{}\"\n", "0".repeat(64)),
            Path::new("/r/imagenext"),
            &Platform::for_os(Os::Linux),
        )
        .unwrap();
        let s = Scope::new(&php);
        assert!(s.skips_dir("imagenext/cache") && s.skips_dir("imagenext/.state"));
        assert!(!s.contains(&rel("imagenext/cache/a.jpg")));
        // Cache outside the root: nothing extra is skipped.
        let s = scope(Form::ServerLocal, "");
        assert!(!s.skips_dir("imagenext"));
    }

    #[test]
    fn folding_beyond_ascii() {
        assert_eq!(folded("CAFÉ/x.jpg", true), "café/x.jpg");
        assert_eq!(folded("CAFÉ/x.jpg", false), "CAFÉ/x.jpg");
        let s = scope(Form::Batch, "exclude = [\"café/**\"]\n");
        assert!(!s.contains(&rel("café/x.jpg")));
        assert_eq!(s.contains(&rel("CAFÉ/x.jpg")), !cfg!(any(windows, target_os = "macos")));
    }
}
