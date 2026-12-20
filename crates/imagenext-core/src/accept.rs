//! Which of our formats a client accepts, from its `Accept` header.
//!
//! Only explicit `image/avif` / `image/webp` entries count. Wildcards
//! (`image/*`, `*/*`) do not: browsers that cannot decode AVIF send them too.

use crate::Format;

/// The formats a client explicitly accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Accepts {
    pub avif: bool,
    pub webp: bool,
}

impl Accepts {
    pub fn parse(header: Option<&str>) -> Accepts {
        let mut a = Accepts::default();
        let Some(h) = header else { return a };
        for item in h.split(',') {
            let mut parts = item.split(';');
            let media = parts.next().unwrap_or("").trim();
            // q=0 means "not acceptable".
            let refused = parts.any(|p| {
                let p = p.trim();
                p.strip_prefix("q=")
                    .or_else(|| p.strip_prefix("Q="))
                    .and_then(|q| q.trim().parse::<f32>().ok())
                    .is_some_and(|q| q <= 0.0)
            });
            if refused {
                continue;
            }
            if media.eq_ignore_ascii_case("image/avif") {
                a.avif = true;
            } else if media.eq_ignore_ascii_case("image/webp") {
                a.webp = true;
            }
        }
        a
    }

    pub fn accepts(&self, f: Format) -> bool {
        match f {
            Format::Avif => self.avif,
            Format::Webp => self.webp,
        }
    }

    /// A normalized value (`avif`, `webp`, `avif,webp` or `none`) for caches
    /// that cannot vary on the raw `Accept` header (see imagenextd's proxy mode).
    pub fn key(&self) -> &'static str {
        match (self.avif, self.webp) {
            (true, true) => "avif,webp",
            (true, false) => "avif",
            (false, true) => "webp",
            (false, false) => "none",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_browser_headers() {
        let chrome = "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8";
        assert_eq!(Accepts::parse(Some(chrome)), Accepts { avif: true, webp: true });
        let safari_16 = "image/webp,image/avif,image/jxl,image/heic,image/heic-sequence,video/*;q=0.8,image/png,image/svg+xml,image/*;q=0.8,*/*;q=0.5";
        assert_eq!(Accepts::parse(Some(safari_16)), Accepts { avif: true, webp: true });
        let firefox_old = "image/webp,*/*";
        assert_eq!(
            Accepts::parse(Some(firefox_old)),
            Accepts {
                avif: false,
                webp: true
            }
        );
        let legacy = "image/png,image/*;q=0.8,*/*;q=0.5";
        assert_eq!(Accepts::parse(Some(legacy)), Accepts::default());
        assert_eq!(Accepts::parse(None), Accepts::default());
    }

    #[test]
    fn q_zero_and_spacing() {
        assert_eq!(
            Accepts::parse(Some("image/avif;q=0, image/webp ; q=0.5")),
            Accepts {
                avif: false,
                webp: true
            }
        );
        assert_eq!(Accepts::parse(Some("IMAGE/AVIF")).key(), "avif");
        assert_eq!(Accepts::parse(Some("image/avif;q=0.0")).key(), "none");
    }

    #[test]
    fn odd_headers() {
        let a = |h: &str| Accepts::parse(Some(h));
        assert_eq!(a("").key(), "none");
        assert_eq!(a(",,,").key(), "none");
        assert_eq!(a("image/webp;q=0.001").key(), "webp", "tiny but not zero");
        assert_eq!(a("image/webp;Q=0").key(), "none");
        assert_eq!(
            a("image/webp; q = 0").key(),
            "webp",
            "`q = 0` is not `q=0`: kept, like most servers"
        );
        assert_eq!(a("image/webp;q=abc").key(), "webp", "an unreadable q is ignored");
        assert_eq!(a("image/webp;q=-1").key(), "none");
        assert_eq!(a("image/webp;level=1;q=0").key(), "none", "q after other parameters");
        assert_eq!(
            a("image/webp, image/webp;q=0").key(),
            "webp",
            "any acceptable entry is enough"
        );
        assert_eq!(a("image/webpx,ximage/avif").key(), "none", "whole media types only");
        assert_eq!(a("  image/AVIF  ,\timage/WebP\t").key(), "avif,webp");
        assert_eq!(a("image/avif").key(), "avif");
        assert!(a("image/avif").accepts(Format::Avif) && !a("image/avif").accepts(Format::Webp));
    }

    proptest::proptest! {
        #[test]
        fn never_panics_and_wildcards_never_count(h in ".{0,80}") {
            let a = Accepts::parse(Some(&h));
            if !h.to_ascii_lowercase().contains("image/avif") {
                proptest::prop_assert!(!a.avif);
            }
            if !h.to_ascii_lowercase().contains("image/webp") {
                proptest::prop_assert!(!a.webp);
            }
        }

        #[test]
        fn q_decides(q in 0.0f32..=1.0) {
            let a = Accepts::parse(Some(&format!("image/webp;q={q}")));
            proptest::prop_assert_eq!(a.webp, q > 0.0);
        }
    }
}
