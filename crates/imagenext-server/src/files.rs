//! Sending a file the way a static web server does: `ETag`, `Last-Modified`,
//! `304` for `If-None-Match` / `If-Modified-Since`, one `Range` (`206`, `416`),
//! `HEAD`.

use std::io::{Seek, SeekFrom};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use http::header::{self, HeaderMap, HeaderValue};
use http::{Method, Response, StatusCode};

use crate::body::{AfterResponse, RespBody};

/// What of the request matters for sending a file.
#[derive(Debug, Clone, Default)]
pub struct Conditional {
    pub head: bool,
    pub if_none_match: Option<String>,
    pub if_modified_since: Option<String>,
    pub range: Option<String>,
    pub if_range: Option<String>,
}

impl Conditional {
    pub fn from_request(method: &Method, h: &HeaderMap) -> Conditional {
        let get = |n: header::HeaderName| h.get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
        Conditional {
            head: method == Method::HEAD,
            if_none_match: get(header::IF_NONE_MATCH),
            if_modified_since: get(header::IF_MODIFIED_SINCE),
            range: get(header::RANGE),
            if_range: get(header::IF_RANGE),
        }
    }
}

/// Headers decided by image/next for this response.
#[derive(Debug, Clone, Default)]
pub struct Extra {
    pub content_type: String,
    pub vary: bool,
    pub cache_control: Option<String>,
    pub debug: Option<String>,
}

/// A strong validator from size and modification time (as nginx does, with
/// nanoseconds so that a quick replacement still changes it).
pub fn etag(md: &std::fs::Metadata) -> String {
    let (secs, nanos) = mtime(md);
    format!("\"{secs:x}.{nanos:x}-{:x}\"", md.len())
}

fn mtime(md: &std::fs::Metadata) -> (u64, u32) {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| (d.as_secs(), d.subsec_nanos()))
        .unwrap_or((0, 0))
}

fn etag_matches(list: &str, tag: &str) -> bool {
    let strip = |t: &str| t.trim().trim_start_matches("W/").to_string();
    let tag = strip(tag);
    list.split(',').any(|t| t.trim() == "*" || strip(t) == tag)
}

/// `bytes=a-b`, `bytes=a-`, `bytes=-n` against `len`. `None`: ignore the header
/// (malformed or several ranges: send everything). `Some(Err)`: unsatisfiable.
fn parse_range(h: &str, len: u64) -> Option<Result<(u64, u64), ()>> {
    let spec = h.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (a, b) = spec.split_once('-')?;
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        if n == 0 || len == 0 {
            return Some(Err(()));
        }
        let n = n.min(len);
        return Some(Ok((len - n, len - 1)));
    }
    let start: u64 = a.parse().ok()?;
    let end: u64 = if b.is_empty() { u64::MAX } else { b.parse().ok()? };
    if end < start {
        return None;
    }
    if start >= len {
        return Some(Err(()));
    }
    Some(Ok((start, end.min(len - 1))))
}

fn hv(s: &str) -> HeaderValue {
    HeaderValue::from_str(s).unwrap_or_else(|_| HeaderValue::from_static("invalid"))
}

fn common(b: http::response::Builder, extra: &Extra, tag: &str, last_modified: &str) -> http::response::Builder {
    let mut b = b
        .header(header::ETAG, hv(tag))
        .header(header::LAST_MODIFIED, hv(last_modified));
    if extra.vary {
        b = b.header(header::VARY, "Accept");
    }
    if let Some(cc) = &extra.cache_control {
        b = b.header(header::CACHE_CONTROL, hv(cc));
    }
    if let Some(d) = &extra.debug {
        b = b.header("x-imagenext", hv(d));
    }
    b
}

/// Builds the response for an opened file. `after` runs once the response
/// has been sent (also for `304` and `HEAD`).
pub fn respond(
    mut file: std::fs::File,
    md: &std::fs::Metadata,
    cond: &Conditional,
    extra: &Extra,
    after: Option<AfterResponse>,
) -> Response<RespBody> {
    let len = md.len();
    let tag = etag(md);
    let modified = md.modified().unwrap_or(UNIX_EPOCH);
    let lm = httpdate::fmt_http_date(modified);

    let not_modified = match (&cond.if_none_match, &cond.if_modified_since) {
        (Some(inm), _) => etag_matches(inm, &tag),
        (None, Some(ims)) => httpdate::parse_http_date(ims)
            .ok()
            .is_some_and(|since| UNIX_EPOCH + Duration::from_secs(mtime(md).0) <= since),
        _ => false,
    };
    if not_modified {
        return common(Response::builder().status(StatusCode::NOT_MODIFIED), extra, &tag, &lm)
            .body(RespBody::empty().after(after))
            .expect("valid response");
    }

    let range_ok = match &cond.if_range {
        None => true,
        Some(ir) if ir.trim().starts_with('"') || ir.trim().starts_with("W/") => ir.trim() == tag,
        Some(ir) => httpdate::parse_http_date(ir).is_ok_and(|t| same_second(t, modified)),
    };
    let range = cond
        .range
        .as_deref()
        .filter(|_| range_ok)
        .and_then(|r| parse_range(r, len));

    let b = common(Response::builder(), extra, &tag, &lm)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, hv(&extra.content_type));
    match range {
        Some(Err(())) => b
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, hv(&format!("bytes */{len}")))
            .header(header::CONTENT_LENGTH, 0)
            .body(RespBody::empty().after(after))
            .expect("valid response"),
        Some(Ok((start, end))) => {
            let n = end - start + 1;
            let body = if cond.head || file.seek(SeekFrom::Start(start)).is_err() {
                RespBody::empty()
            } else {
                RespBody::file(file, n)
            };
            b.status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, hv(&format!("bytes {start}-{end}/{len}")))
                .header(header::CONTENT_LENGTH, n)
                .body(body.after(after))
                .expect("valid response")
        }
        None => {
            let body = if cond.head {
                RespBody::empty()
            } else {
                RespBody::file(file, len)
            };
            b.status(StatusCode::OK)
                .header(header::CONTENT_LENGTH, len)
                .body(body.after(after))
                .expect("valid response")
        }
    }
}

fn same_second(a: SystemTime, b: SystemTime) -> bool {
    let s = |t: SystemTime| t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    s(a) == s(b)
}

/// `Content-Type` by extension for the files the server sends.
pub fn content_type(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" | "jpe" | "jfif" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "xml" => "application/xml",
        "txt" => "text/plain; charset=utf-8",
        "pdf" => "application/pdf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

/// A short plain-text response (errors, health).
pub fn text(status: StatusCode, msg: &str, head: bool) -> Response<RespBody> {
    let body = if head {
        RespBody::empty()
    } else {
        RespBody::bytes(format!("{msg}\n"))
    };
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CONTENT_LENGTH, msg.len() + 1)
        .body(body)
        .expect("valid response")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-9", 100), Some(Ok((0, 9))));
        assert_eq!(parse_range("bytes=90-", 100), Some(Ok((90, 99))));
        assert_eq!(parse_range("bytes=90-500", 100), Some(Ok((90, 99))));
        assert_eq!(parse_range("bytes=-10", 100), Some(Ok((90, 99))));
        assert_eq!(parse_range("bytes=-500", 100), Some(Ok((0, 99))));
        assert_eq!(parse_range("bytes=100-", 100), Some(Err(())));
        assert_eq!(parse_range("bytes=0-1,5-6", 100), None);
        assert_eq!(parse_range("items=0-1", 100), None);
        assert_eq!(parse_range("bytes=5-1", 100), None);
    }

    #[test]
    fn etags() {
        assert!(etag_matches("\"a\", \"b\"", "\"b\""));
        assert!(etag_matches("W/\"b\"", "\"b\""));
        assert!(etag_matches("*", "\"b\""));
        assert!(!etag_matches("\"c\"", "\"b\""));
    }

    fn md_file(bytes: &[u8]) -> (std::fs::File, std::fs::Metadata, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.jpg");
        std::fs::write(&p, bytes).unwrap();
        let f = std::fs::File::open(&p).unwrap();
        let md = f.metadata().unwrap();
        (f, md, dir)
    }

    fn get(bytes: &[u8], cond: Conditional) -> (Response<RespBody>, String) {
        let (f, md, _d) = md_file(bytes);
        let extra = Extra {
            content_type: "image/jpeg".into(),
            vary: true,
            cache_control: Some("public, max-age=5".into()),
            debug: Some("original".into()),
        };
        (respond(f, &md, &cond, &extra, None), etag(&md))
    }

    fn h<'a>(r: &'a Response<RespBody>, n: &str) -> &'a str {
        r.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("")
    }

    #[test]
    fn more_ranges() {
        assert_eq!(parse_range("bytes=-0", 100), Some(Err(())));
        assert_eq!(parse_range("bytes=-5", 0), Some(Err(())));
        assert_eq!(parse_range("bytes=0-", 0), Some(Err(())));
        assert_eq!(parse_range(" bytes= 2 - 3 ", 100), Some(Ok((2, 3))));
        assert_eq!(parse_range("bytes=x-3", 100), None);
        assert_eq!(parse_range("bytes=3", 100), None);
        assert_eq!(parse_range("bytes=1-x", 100), None);
    }

    #[test]
    fn conditional_requests() {
        let data = b"0123456789";
        let (r, tag) = get(data, Conditional::default());
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(h(&r, "content-length"), "10");
        assert_eq!(h(&r, "accept-ranges"), "bytes");
        assert_eq!(h(&r, "vary"), "Accept");
        assert_eq!(h(&r, "cache-control"), "public, max-age=5");
        assert_eq!(h(&r, "x-imagenext"), "original");
        let lm = h(&r, "last-modified").to_string();
        assert!(tag.starts_with('"') && tag.ends_with('"'));

        // If-None-Match wins over If-Modified-Since.
        let (r, _) = get(
            data,
            Conditional {
                if_none_match: Some("\"other\"".into()),
                if_modified_since: Some(lm.clone()),
                ..Default::default()
            },
        );
        assert_eq!(r.status(), StatusCode::OK);
        let (r, _) = get(
            data,
            Conditional {
                if_none_match: Some("*".into()),
                ..Default::default()
            },
        );
        assert_eq!(r.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(h(&r, "vary"), "Accept", "a 304 carries the same Vary");
        // An older date: modified since.
        let (r, _) = get(
            data,
            Conditional {
                if_modified_since: Some("Mon, 01 Jan 1990 00:00:00 GMT".into()),
                ..Default::default()
            },
        );
        assert_eq!(r.status(), StatusCode::OK);
        // An invalid date is ignored.
        let (r, _) = get(
            data,
            Conditional {
                if_modified_since: Some("yesterday".into()),
                ..Default::default()
            },
        );
        assert_eq!(r.status(), StatusCode::OK);
    }

    #[test]
    fn if_range_and_range() {
        let data = b"0123456789";
        let (r, tag) = get(data, Conditional::default());
        let lm = h(&r, "last-modified").to_string();
        let range = |if_range: Option<&str>, range: &str, head: bool| {
            get(
                data,
                Conditional {
                    range: Some(range.into()),
                    if_range: if_range.map(String::from),
                    head,
                    ..Default::default()
                },
            )
            .0
        };
        // Each call writes a new file (another tag): If-Range by date, whole seconds.
        let r = range(Some(&lm), "bytes=2-4", false);
        assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(h(&r, "content-range"), "bytes 2-4/10");
        assert_eq!(h(&r, "content-length"), "3");
        assert_eq!(
            range(Some("Mon, 01 Jan 1990 00:00:00 GMT"), "bytes=2-4", false).status(),
            StatusCode::OK
        );
        assert_eq!(range(Some("not a date"), "bytes=2-4", false).status(), StatusCode::OK);
        // A weak tag never satisfies If-Range.
        assert_eq!(
            range(Some(&format!("W/{tag}")), "bytes=2-4", false).status(),
            StatusCode::OK
        );
        // Several ranges: the whole file.
        assert_eq!(range(None, "bytes=0-1,4-5", false).status(), StatusCode::OK);
        let r = range(None, "bytes=20-", false);
        assert_eq!(r.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(h(&r, "content-range"), "bytes */10");
        let r = range(None, "bytes=0-0", true);
        assert_eq!(r.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(h(&r, "content-length"), "1");
        assert!(http_body::Body::is_end_stream(r.body()), "HEAD sends no body");
    }

    #[test]
    fn content_types() {
        for (n, t) in [
            ("a.JPG", "image/jpeg"),
            ("a.jfif", "image/jpeg"),
            ("a.css", "text/css; charset=utf-8"),
            ("a.mjs", "text/javascript; charset=utf-8"),
            ("a.json", "application/json"),
            ("a.xml", "application/xml"),
            ("a.txt", "text/plain; charset=utf-8"),
            ("a.pdf", "application/pdf"),
            ("a.woff", "font/woff"),
            ("a.woff2", "font/woff2"),
            ("a.mp4", "video/mp4"),
            ("a.webm", "video/webm"),
            ("a.svg", "image/svg+xml"),
            ("a.ico", "image/x-icon"),
            ("a.tiff", "image/tiff"),
            ("a.bmp", "image/bmp"),
            ("Makefile", "application/octet-stream"),
            ("a.unknown", "application/octet-stream"),
        ] {
            assert_eq!(content_type(n), t, "{n}");
        }
        let t = text(StatusCode::NOT_FOUND, "not found", true);
        assert_eq!(h(&t, "content-length"), "10", "HEAD keeps the length of the GET");
        assert!(http_body::Body::is_end_stream(t.body()));
    }
}
