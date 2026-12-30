//! The cache layout: how an original maps to its variants, its marks and its
//! metadata key. Every form uses these functions, so a cache built by
//! one form (e.g. the batch) is served unchanged by another (e.g. nginx with a
//! generated config, which only checks that `<cache>/<rel>.webp` exists).
//!
//! ```text
//! <root>/img/a.jpg          original
//! <cache>/img/a.jpg.webp    variants: the extension is appended, so a.jpg
//! <cache>/img/a.jpg.avif    and a.png never collide
//! <cache>/img/a.jpg.avif.none  mark: AVIF rejected, unsupported or failed (empty)
//! ```
//!
//! Everything that is never served (settings, records, locks) lives in
//! `state_dir`, apart from the cache.

use std::path::{Component, Path, PathBuf};

use percent_encoding::percent_decode_str;
use sha1::{Digest, Sha1};

use crate::Format;

/// A validated path of an original relative to the source root, with `/`
/// separators, no `.` / `..` / empty segments, valid UTF-8. It is the key of
/// the metadata store.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RelPath(String);

/// Why a path was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathError {
    NotAbsolute,
    /// `.`, `..`, or a decoded `/` or `\` inside a segment.
    Traversal,
    /// NUL or another character no file name may contain.
    BadCharacter,
    /// Bad percent-encoding or not UTF-8.
    Encoding,
    /// The path is outside the source root.
    OutsideRoot,
    Empty,
}

impl RelPath {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// From the path of a request URL (`/img/a%20b.jpg?v=2`). The query and
    /// fragment are ignored: for a local original they never change the file.
    pub fn from_url_path(url_path: &str) -> Result<RelPath, PathError> {
        let path = url_path.split(['?', '#']).next().unwrap_or("");
        let rest = path.strip_prefix('/').ok_or(PathError::NotAbsolute)?;
        let mut segments = Vec::new();
        for raw in rest.split('/') {
            if raw.is_empty() {
                continue; // `//` like nginx merge_slashes
            }
            let seg = percent_decode_str(raw).decode_utf8().map_err(|_| PathError::Encoding)?;
            check_segment(&seg)?;
            segments.push(seg.into_owned());
        }
        if segments.is_empty() {
            return Err(PathError::Empty);
        }
        Ok(RelPath(segments.join("/")))
    }

    /// From a file system path the host server resolved (Apache `r->filename`,
    /// nginx `$request_filename`). Must lie under `root`.
    pub fn from_file(root: &Path, file: &Path) -> Result<RelPath, PathError> {
        let rel = file.strip_prefix(root).map_err(|_| PathError::OutsideRoot)?;
        let mut segments = Vec::new();
        for c in rel.components() {
            match c {
                Component::Normal(s) => {
                    let s = s.to_str().ok_or(PathError::Encoding)?;
                    check_segment(s)?;
                    segments.push(s.to_string());
                }
                Component::CurDir => {}
                _ => return Err(PathError::Traversal),
            }
        }
        if segments.is_empty() {
            return Err(PathError::Empty);
        }
        Ok(RelPath(segments.join("/")))
    }

    /// Parses a key read back from the metadata store.
    pub fn parse(s: &str) -> Result<RelPath, PathError> {
        if s.is_empty() {
            return Err(PathError::Empty);
        }
        for seg in s.split('/') {
            if seg.is_empty() {
                return Err(PathError::Traversal);
            }
            check_segment(seg)?;
        }
        Ok(RelPath(s.to_string()))
    }

    /// The extension of the last segment, if any. For a proxy path with a
    /// query (`img/a.jpg{q}/w=300__<sha1>`, see [`proxy_query_suffix`]) it is
    /// the extension of the URL path (`jpg`).
    pub fn extension(&self) -> Option<&str> {
        let path = match self.0.rfind(QUERY_MARK) {
            Some(i) if is_query_name(&self.0[i + QUERY_MARK.len()..]) => &self.0[..i],
            _ => &self.0,
        };
        let name = path.rsplit('/').next()?;
        let (stem, ext) = name.rsplit_once('.')?;
        (!stem.is_empty()).then_some(ext)
    }

    /// True when this path lies under `prefix` (a relative directory).
    pub fn starts_with(&self, prefix: &Path) -> bool {
        Path::new(&self.0).starts_with(prefix)
    }

    fn to_native(&self) -> PathBuf {
        self.0.split('/').collect()
    }

    pub fn source_path(&self, root: &Path) -> PathBuf {
        root.join(self.to_native())
    }

    /// `<cache>/<rel>.<webp|avif>`
    pub fn variant_path(&self, cache: &Path, format: Format) -> PathBuf {
        let mut p = cache.join(self.to_native()).into_os_string();
        p.push(".");
        p.push(format.extension());
        PathBuf::from(p)
    }

    /// `<cache>/<rel>.<webp|avif>.none`: this format was not adopted
    /// (rejected, unsupported or failed). Empty; carries the original's time.
    pub fn mark_path(&self, cache: &Path, format: Format) -> PathBuf {
        let mut p = self.variant_path(cache, format).into_os_string();
        p.push(MARK_SUFFIX);
        PathBuf::from(p)
    }
}

impl std::fmt::Display for RelPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn check_segment(seg: &str) -> Result<(), PathError> {
    if seg == "." || seg == ".." {
        return Err(PathError::Traversal);
    }
    if seg.contains(['/', '\\']) {
        return Err(PathError::Traversal);
    }
    if seg.chars().any(|c| c == '\0' || c.is_control()) {
        return Err(PathError::BadCharacter);
    }
    // Characters Windows forbids in file names. Rejecting them everywhere keeps
    // a cache portable between systems.
    if seg.contains([':', '*', '?', '"', '<', '>', '|']) {
        return Err(PathError::BadCharacter);
    }
    if cfg!(windows) && windows_alias(seg) {
        return Err(PathError::BadCharacter);
    }
    Ok(())
}

/// A name Windows resolves to another file than it spells, which would slip past the checks on the spelling
/// (hidden segments, `exclude`): an 8.3 short name (`GIT~1` opens `.git`), a trailing dot or space (dropped:
/// `a.png.` opens `a.png`), or a device (`CON`, `COM1.png`, `nul.txt`). Refused on Windows only: elsewhere
/// these are ordinary names.
pub fn windows_alias(seg: &str) -> bool {
    if seg.ends_with(['.', ' ']) {
        return true;
    }
    let b = seg.as_bytes();
    if b.windows(2).any(|w| w[0] == b'~' && w[1].is_ascii_digit()) {
        return true;
    }
    let stem = seg
        .split('.')
        .next()
        .unwrap_or(seg)
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(
                &stem[3..],
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            ))
}

/// `<prefix>__<40 hex>`, the last segment [`proxy_query_suffix`] makes.
fn is_query_name(name: &str) -> bool {
    !name.contains('/')
        && name.len() >= 42
        && name.is_char_boundary(name.len() - 42)
        && name[name.len() - 42..].starts_with("__")
        && name[name.len() - 40..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Separates a proxy URL path from its query in a cache path ([`proxy_query_suffix`]).
pub const QUERY_MARK: &str = "{q}/";

/// Suffix of a mark file.
pub const MARK_SUFFIX: &str = ".none";

/// Relative cache path for an upstream URL with a query (imagenextd in proxy
/// mode), following lightfile-proxy-v2's filecache: the path is kept, a query
/// becomes `<path>{q}/<first 12 chars>__<sha1 of the query>`. `{q}` replaces
/// LightFile's `?`, which Windows does not allow in file names; after URL
/// normalization `{` and `}` only appear percent-encoded, so `{q}` cannot clash
/// with a real path.
pub fn proxy_query_suffix(query: &str) -> String {
    // encodeURI(): unreserved and reserved characters stay, other bytes are %XX.
    let encoded: String = query
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.!~*'();/?:@&=+$,#".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    let mut prefix: String = encoded.chars().take(12).collect();
    // The prefix becomes a file name: neutralize what file names cannot hold.
    prefix = prefix.replace(['/', '?', ':', '*', '"', '<', '>', '|', '\\'], "_");
    // A leading dot would make it a hidden file, which is never stored: `?.x` would reach the origin every time.
    if prefix.starts_with('.') {
        prefix.replace_range(..1, "_");
    }
    format!("{{q}}/{prefix}__{}", hex(&Sha1::digest(query.as_bytes())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_aliases() {
        for a in [
            "GIT~1",
            "PROGRA~1",
            "a~12.png",
            "CON",
            "con.png",
            "Com1.jpg",
            "LPT9",
            "COM¹.png",
            "nul .txt",
            "a.png.",
            "a.png ",
            "CONOUT$",
        ] {
            assert!(windows_alias(a), "{a}");
        }
        for a in [
            "a.png",
            "console.png",
            "com.png",
            "com10.png",
            "lpt.jpg",
            "a~b.png",
            "~.png",
            ".git",
            "auxiliary.gif",
        ] {
            assert!(!windows_alias(a), "{a}");
        }
        // Refused as a segment only on Windows.
        assert_eq!(RelPath::from_url_path("/GIT~1/a.png").is_err(), cfg!(windows));
    }

    #[test]
    fn url_paths() {
        assert_eq!(RelPath::from_url_path("/img/a.jpg").unwrap().as_str(), "img/a.jpg");
        assert_eq!(
            RelPath::from_url_path("/img/a%20b.jpg?v=3#x").unwrap().as_str(),
            "img/a b.jpg"
        );
        assert_eq!(RelPath::from_url_path("//img///a.jpg").unwrap().as_str(), "img/a.jpg");
        assert_eq!(
            RelPath::from_url_path("/%E7%94%BB%E5%83%8F.png").unwrap().as_str(),
            "画像.png"
        );
        assert_eq!(RelPath::from_url_path("img/a.jpg"), Err(PathError::NotAbsolute));
        assert_eq!(RelPath::from_url_path("/"), Err(PathError::Empty));
        for bad in [
            "/../etc/passwd",
            "/img/../../x.jpg",
            "/a/%2e%2e/b.jpg",
            "/a%2Fb.jpg",
            "/a%5Cb.jpg",
        ] {
            assert_eq!(RelPath::from_url_path(bad), Err(PathError::Traversal), "{bad}");
        }
        assert_eq!(RelPath::from_url_path("/a%00.jpg"), Err(PathError::BadCharacter));
        assert_eq!(RelPath::from_url_path("/c:x.jpg"), Err(PathError::BadCharacter));
        assert_eq!(RelPath::from_url_path("/%FF.jpg"), Err(PathError::Encoding));
    }

    #[test]
    fn file_paths() {
        let root = Path::new("/var/www/html");
        assert_eq!(
            RelPath::from_file(root, Path::new("/var/www/html/img/a.jpg"))
                .unwrap()
                .as_str(),
            "img/a.jpg"
        );
        assert_eq!(
            RelPath::from_file(root, Path::new("/var/www/other/a.jpg")),
            Err(PathError::OutsideRoot)
        );
        assert_eq!(
            RelPath::from_file(root, Path::new("/var/www/html/../x.jpg")),
            Err(PathError::Traversal)
        );
    }

    #[test]
    fn layout() {
        let rel = RelPath::from_url_path("/img/a.JPG").unwrap();
        assert_eq!(rel.extension(), Some("JPG"));
        assert_eq!(RelPath::parse(".htaccess").unwrap().extension(), None);
        let cache = Path::new("/c");
        assert_eq!(rel.variant_path(cache, Format::Webp), Path::new("/c/img/a.JPG.webp"));
        assert_eq!(rel.variant_path(cache, Format::Avif), Path::new("/c/img/a.JPG.avif"));
        assert_eq!(rel.source_path(Path::new("/r")), Path::new("/r/img/a.JPG"));
        assert_eq!(rel.mark_path(cache, Format::Avif), Path::new("/c/img/a.JPG.avif.none"));
        assert!(rel.starts_with(Path::new("img")));
        assert!(!rel.starts_with(Path::new("im")));
        assert!(RelPath::parse("a//b").is_err());
    }

    #[test]
    fn proxy_query() {
        let s = proxy_query_suffix("w=300&v=2");
        assert!(s.starts_with("{q}/w=300&v=2__"), "{s}");
        assert_eq!(s.len(), "{q}/".len() + 9 + 2 + 40);
        let long = proxy_query_suffix("a/b?c=d:e*f&g=h&i=j");
        assert!(!long["{q}/".len()..].contains(['/', '?', ':', '*']), "{long}");
        assert_ne!(proxy_query_suffix("v=1"), proxy_query_suffix("v=2"));
        let rel = RelPath::parse(&format!("img/a.JPG{s}")).unwrap();
        assert_eq!(rel.extension(), Some("JPG"));
        assert_eq!(RelPath::parse("img{q}/a.png").unwrap().extension(), Some("png"));
        assert_eq!(RelPath::parse("a.jpg{q}/x").unwrap().extension(), None);
        assert!(proxy_query_suffix("q=画").starts_with("{q}/q=%E7%94%BB__"));
    }

    #[test]
    fn spaces_unicode_and_case_are_kept() {
        for (url, rel) in [
            ("/My%20Photos/IMG%201.JPG", "My Photos/IMG 1.JPG"),
            ("/My Photos/a.jpg", "My Photos/a.jpg"),
            ("/caf%C3%A9.png", "café"),
            ("/写真/猫.gif", "写真/猫.gif"),
            ("/a+b.jpg", "a+b.jpg"),
            ("/...jpg", "...jpg"),
            ("/a..b.jpg", "a..b.jpg"),
            ("/.hidden/a.jpg", ".hidden/a.jpg"),
        ] {
            let got = RelPath::from_url_path(url).unwrap();
            if rel == "café" {
                assert_eq!(got.as_str(), "café.png");
            } else {
                assert_eq!(got.as_str(), rel, "{url}");
            }
        }
        // NFC and NFD stay distinct (the file system decides; nothing is normalized).
        assert_ne!(
            RelPath::from_url_path("/caf%C3%A9.jpg").unwrap(),
            RelPath::from_url_path("/cafe%CC%81.jpg").unwrap()
        );
        assert_ne!(RelPath::parse("A.jpg").unwrap(), RelPath::parse("a.jpg").unwrap());
        assert_eq!(RelPath::parse("a.jpg.").unwrap().extension(), Some(""));
        assert_eq!(RelPath::parse("noext").unwrap().extension(), None);
    }

    #[test]
    fn dot_segments_and_encoded_traversal() {
        for bad in [
            "/.",
            "/./a.jpg",
            "/a/./b.jpg",
            "/%2e/a.jpg",
            "/%2E%2E/a.jpg",
            "/a/..",
            "/..%2fa.jpg",
            "/..%5ca.jpg",
            "/a\\..\\b.jpg",
        ] {
            assert_eq!(RelPath::from_url_path(bad), Err(PathError::Traversal), "{bad}");
        }
        // Double encoding stays literal: `%252e` is the name `%2e`.
        assert_eq!(
            RelPath::from_url_path("/%252e%252e/a.jpg").unwrap().as_str(),
            "%2e%2e/a.jpg"
        );
        for bad in [
            "/a%0a.jpg",
            "/a%7f.jpg",
            "/a%3f.jpg",
            "/a*.jpg",
            "/a|b.jpg",
            "/a%22.jpg",
            "/a<b>.jpg",
        ] {
            assert_eq!(RelPath::from_url_path(bad), Err(PathError::BadCharacter), "{bad}");
        }
        assert_eq!(
            RelPath::from_url_path("/a%zz.jpg").unwrap().as_str(),
            "a%zz.jpg",
            "not an escape: literal"
        );
        assert_eq!(
            RelPath::from_url_path("/%C3"),
            Err(PathError::Encoding),
            "truncated UTF-8"
        );
        assert_eq!(RelPath::from_url_path("?x"), Err(PathError::NotAbsolute));
        assert_eq!(RelPath::from_url_path("///?x"), Err(PathError::Empty));
        assert_eq!(RelPath::parse(""), Err(PathError::Empty));
        assert_eq!(
            RelPath::parse("/a.jpg"),
            Err(PathError::Traversal),
            "a stored key is relative"
        );
        assert_eq!(RelPath::parse("a/../b.jpg"), Err(PathError::Traversal));
        assert_eq!(
            RelPath::from_file(Path::new("/r"), Path::new("/r")),
            Err(PathError::Empty)
        );
    }

    proptest::proptest! {
        /// Whatever a client sends, an accepted path stays inside the root and
        /// reads back as the same key.
        #[test]
        fn accepted_paths_stay_inside_and_round_trip(url in "/[a-zA-Z0-9 ._%/\\\\\\-]{0,30}") {
            if let Ok(rel) = RelPath::from_url_path(&url) {
                proptest::prop_assert_eq!(RelPath::parse(rel.as_str()), Ok(rel.clone()));
                let root = Path::new("/r");
                let src = rel.source_path(root);
                proptest::prop_assert!(src.starts_with(root));
                proptest::prop_assert!(src.components().all(|c| matches!(c, Component::RootDir | Component::Normal(_))));
                proptest::prop_assert_eq!(RelPath::from_file(root, &src), Ok(rel));
            }
        }
    }
}
