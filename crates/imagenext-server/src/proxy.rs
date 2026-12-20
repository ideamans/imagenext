//! Proxy mode: originals are copied from the origin into `root`, then served
//! and converted as in local mode.
//!
//! * A copy is fresh for `revalidate` after it was fetched or revalidated; a
//!   request for a stale copy asks the origin first (`If-None-Match` /
//!   `If-Modified-Since`): `304` keeps it, `200` replaces it, `404` removes it
//!   with its variants.
//! * `401`, `403` and `410` mean the origin no longer gives the image to
//!   anyone: like `404`, the copy and its variants are removed, and the
//!   origin's response passes through (a copy is never served past a refusal).
//! * Origin errors (another status, no connection, `origin_timeout`) serve the
//!   copy if there is one; otherwise the origin's response passes through
//!   (`502` unreachable, `504` timeout). Errors and `404` are remembered for
//!   `error_cache`.
//! * The validators and the fetch time of each copy are kept in
//!   `<state_dir>/origin/<rel>.json`, so a restart does not revalidate
//!   everything.
//! * No cookies, no `Authorization` go to the origin. Requests that are not
//!   images we convert pass through unchanged and are not stored.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http::header::{self, HeaderMap, HeaderName, HeaderValue};
use http::{Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Empty, Limited};
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use imagenext_core::config::Origin;
use imagenext_core::layout::proxy_query_suffix;
use imagenext_core::log::{events, Event};
use imagenext_core::perms::{self, AtomicWrite, Perms};
use imagenext_core::{Config, Error, RelPath};
use serde::{Deserialize, Serialize};

use crate::app::{App, OriginNote};
use crate::body::RespBody;
use crate::files::{self, Conditional};

type HttpsClient = Client<hyper_rustls::HttpsConnector<HttpConnector>, Empty<Bytes>>;
pub type Clock = Arc<dyn Fn() -> SystemTime + Send + Sync>;

/// Largest origin error body kept for `error_cache`.
const ERROR_BODY_LIMIT: usize = 64 * 1024;
const STRIPES: usize = 64;

/// Logged (warn) when the origin fails: no connection, a timeout, or a status
/// other than 200 / 304 / 404 for an image.
pub const ORIGIN_ERROR: &str = "origin.error";

/// What the proxy knows about one copy.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CopyMeta {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// Unix seconds of the last fetch or revalidation.
    pub fetched: u64,
}

/// An origin response replayed for `error_cache`.
#[derive(Debug, Clone)]
struct Reply {
    status: StatusCode,
    headers: Vec<(HeaderName, HeaderValue)>,
    body: Bytes,
}

/// Remembered errors kept at most (each with up to `ERROR_BODY_LIMIT` of body): memory stays bounded however many
/// distinct failing URLs are asked for.
const MAX_REMEMBERED: usize = 1024;

struct Remembered {
    until: SystemTime,
    reply: Reply,
}

pub struct Proxy {
    origin: Origin,
    host: String,
    timeout: Duration,
    error_cache: Duration,
    revalidate: Duration,
    client: HttpsClient,
    errors: Mutex<HashMap<String, Remembered>>,
    stripes: Vec<tokio::sync::Mutex<()>>,
    clock: Mutex<Clock>,
    user_agent: String,
}

impl Proxy {
    pub fn new(cfg: &Config) -> Result<Proxy, Error> {
        let s = cfg.server.as_ref().expect("server settings");
        let origin = s.origin.clone().expect("proxy mode");
        // ring (not aws-lc-rs): no CMake/NASM toolchain needed on every target.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let https = hyper_rustls::HttpsConnectorBuilder::new()
            .with_provider_and_webpki_roots(provider)
            .map_err(|e| Error::Config(format!("TLS: {e}")))?
            .https_or_http()
            .enable_http1()
            .build();
        let client = Client::builder(TokioExecutor::new())
            .pool_idle_timeout(Duration::from_secs(30))
            .build(https);
        Ok(Proxy {
            host: s.origin_host.clone(),
            timeout: Duration::from_secs(s.origin_timeout.0),
            error_cache: Duration::from_secs(s.error_cache.0),
            revalidate: Duration::from_secs(s.revalidate.0),
            origin,
            client,
            errors: Mutex::new(HashMap::new()),
            stripes: (0..STRIPES).map(|_| tokio::sync::Mutex::new(())).collect(),
            clock: Mutex::new(Arc::new(SystemTime::now)),
            user_agent: format!("imagenext-server/{}", env!("CARGO_PKG_VERSION")),
        })
    }

    /// Replaces the clock (tests).
    pub fn set_clock(&self, c: Clock) {
        *self.clock.lock().unwrap() = c;
    }

    fn now(&self) -> SystemTime {
        (self.clock.lock().unwrap())()
    }

    fn origin_url(&self, path: &str, query: Option<&str>) -> String {
        match query {
            Some(q) => format!("{}{path}?{q}", self.origin.url),
            None => format!("{}{path}", self.origin.url),
        }
    }

    fn remembered(&self, key: &str) -> Option<Reply> {
        let now = self.now();
        let mut m = self.errors.lock().unwrap();
        match m.get(key) {
            Some(r) if r.until > now => Some(r.reply.clone()),
            Some(_) => {
                m.remove(key);
                None
            }
            None => None,
        }
    }

    fn remember(&self, key: &str, reply: &Reply) {
        if self.error_cache.is_zero() {
            return;
        }
        let now = self.now();
        let mut m = self.errors.lock().unwrap();
        if m.len() >= MAX_REMEMBERED {
            m.retain(|_, r| r.until > now);
            if m.len() >= MAX_REMEMBERED {
                // Full of live entries (many distinct failing URLs): not remembered, the origin is asked again.
                return;
            }
        }
        // Replayed to other clients: never with the cookies the origin set for the first one.
        let mut reply = reply.clone();
        reply
            .headers
            .retain(|(k, _)| *k != header::SET_COOKIE && k.as_str() != "set-cookie2");
        m.insert(
            key.to_string(),
            Remembered {
                until: now + self.error_cache,
                reply,
            },
        );
    }

    fn forget(&self, key: &str) {
        self.errors.lock().unwrap().remove(key);
    }

    fn stripe(&self, key: &str) -> &tokio::sync::Mutex<()> {
        let h = key
            .bytes()
            .fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize));
        &self.stripes[h % STRIPES]
    }

    /// `GET <origin>/` for `check`: the status, or why there is none.
    pub async fn probe(&self, timeout: Duration) -> Result<StatusCode, String> {
        let req = self
            .base_request(&format!("{}/", self.origin.url), Method::GET)
            .body(Empty::<Bytes>::new())
            .map_err(|e| e.to_string())?;
        match tokio::time::timeout(timeout, self.client.request(req)).await {
            Err(_) => Err(format!("no answer within {}s", timeout.as_secs())),
            Ok(Err(e)) => Err(error_chain(&e)),
            Ok(Ok(r)) => Ok(r.status()),
        }
    }

    fn base_request(&self, url: &str, method: Method) -> http::request::Builder {
        Request::builder()
            .method(method)
            .uri(url)
            .header(header::HOST, &self.host)
            .header(header::USER_AGENT, &self.user_agent)
    }
}

fn meta_path(cfg: &Config, rel: &RelPath) -> std::path::PathBuf {
    let mut p = rel.source_path(&cfg.state_dir.join("origin")).into_os_string();
    p.push(".json");
    p.into()
}

fn read_meta(cfg: &Config, rel: &RelPath) -> Option<CopyMeta> {
    let text = std::fs::read(meta_path(cfg, rel)).ok()?;
    serde_json::from_slice(&text).ok()
}

fn write_meta(cfg: &Config, rel: &RelPath, m: &CopyMeta) -> Result<(), Error> {
    let path = meta_path(cfg, rel);
    let perms = Perms::state(cfg)?;
    if let Some(dir) = path.parent() {
        perms::create_dir_all(dir, &perms)?;
    }
    perms::write_atomic(
        &path,
        AtomicWrite {
            bytes: &serde_json::to_vec(m).expect("serializes"),
            perms,
            modified: None,
            on_retry: None,
        },
    )
}

fn unix(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn io_err(path: &std::path::Path, e: std::io::Error) -> Error {
    Error::Io {
        path: path.display().to_string(),
        source: e,
    }
}

/// The outcome of asking the origin.
enum Asked {
    /// A new copy was stored (or the same bytes again).
    Stored,
    NotModified,
    NotFound,
    /// `401` / `403` / `410`: the copy is removed, the origin's answer is sent.
    Refused(Reply),
    /// Too large to keep: the response passes through.
    PassThrough(Response<hyper::body::Incoming>),
    Failed(Reply),
}

fn reply_of(status: StatusCode, msg: &str) -> Reply {
    Reply {
        status,
        headers: vec![(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        )],
        body: Bytes::from(format!("{msg}\n")),
    }
}

fn send_reply(r: &Reply, head: bool) -> Response<RespBody> {
    let mut b = Response::builder().status(r.status);
    for (k, v) in &r.headers {
        b = b.header(k, v);
    }
    let body = if head {
        RespBody::empty()
    } else {
        RespBody::bytes(r.body.clone())
    };
    b.header(header::CONTENT_LENGTH, r.body.len())
        .body(body)
        .expect("valid response")
}

const HOP_BY_HOP: [&str; 9] = [
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "proxy-connection",
];

fn copy_headers(from: &HeaderMap, skip_length: bool) -> Vec<(HeaderName, HeaderValue)> {
    from.iter()
        .filter(|(k, _)| !HOP_BY_HOP.contains(&k.as_str()))
        .filter(|(k, _)| !(skip_length && *k == header::CONTENT_LENGTH))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

const QUERY_MARK_TEXT: &str = "{q}";

/// `/` + the segments of `rel`, percent-encoded: unreserved characters, sub-delimiters, `:` and `@` stay.
fn canonical_path(rel: &RelPath) -> String {
    let mut out = String::with_capacity(rel.as_str().len() + 1);
    for seg in rel.as_str().split('/') {
        out.push('/');
        for b in seg.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@".contains(&b) {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

/// Whether a URL path ends in one of the image extensions (`extensions`):
/// such a path that cannot be a file name (`..`, a hidden segment, bad
/// encoding) is refused with 400; any other is passed to the origin.
fn looks_like_image(app: &App, path: &str) -> bool {
    let last = path.rsplit('/').next().unwrap_or("");
    match last.rsplit_once('.') {
        Some((_, ext)) => app.cfg.is_image_extension(ext),
        None => false,
    }
}

/// A request for something other than an image: `404`, never relayed to the origin.
fn not_an_image(app: &App, path: &str, head: bool) -> Response<RespBody> {
    app.log.emit(
        Event::debug(events::PATH_REJECTED)
            .field("url", path.to_string())
            .text(format!("{path}: not an image (extensions), not relayed")),
    );
    files::text(StatusCode::NOT_FOUND, "not found", head)
}

/// Handles one request in proxy mode.
pub async fn handle(app: &'static App, req: Request<hyper::body::Incoming>) -> Response<RespBody> {
    let proxy = app.proxy.as_ref().expect("proxy mode");
    let cond = Conditional::from_request(req.method(), req.headers());
    let path = req.uri().path().to_string();
    let query = req.uri().query().filter(|q| !q.is_empty()).map(str::to_string);
    let base = match RelPath::from_url_path(&path) {
        Ok(r) => r,
        // Anything whose name is not an image (`/`, a directory, `/server-status`, `/../etc/passwd`): 404. The
        // proxy is put in front of image paths only, and relaying the rest would let anyone reach the origin as
        // the proxy, which an origin may trust more than the internet (security assessment D-19).
        Err(_) if !looks_like_image(app, &path) => return not_an_image(app, &path, cond.head),
        Err(e) => {
            app.log.emit(
                Event::debug(events::PATH_REJECTED)
                    .field("url", path.clone())
                    .text(format!("{e:?}")),
            );
            return files::text(StatusCode::BAD_REQUEST, "bad request", cond.head);
        }
    };
    if base.as_str().contains(QUERY_MARK_TEXT) {
        // `{q}` separates a query in cache paths: a decoded `%7Bq%7D` must not reach another URL's copy.
        return files::text(StatusCode::BAD_REQUEST, "bad request", cond.head);
    }
    let rel = match &query {
        None => Some(base.clone()),
        Some(q) => RelPath::parse(&format!("{base}{}", proxy_query_suffix(q))).ok(),
    };
    let rel = match rel {
        Some(r) if app.is_candidate(&base) && app.is_candidate(&r) => r,
        // Not an image at all: 404, as above.
        _ if !looks_like_image(app, &path) => return not_an_image(app, &path, cond.head),
        // An image we do not convert (`exclude`, `min_size`…): passed through unchanged, not stored.
        _ => return pass_through(app, proxy, req, &path, query.as_deref()).await,
    };
    let accept = req
        .headers()
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let request_id = req
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let cfg = app.cfg;
    let copy = rel.source_path(&cfg.root);
    let key = rel.as_str().to_string();

    let serve = |note: OriginNote| {
        let rel = rel.clone();
        let accept = accept.clone();
        let cond = cond.clone();
        let request_id = request_id.clone();
        async move {
            tokio::task::spawn_blocking(move || app.serve(&rel, accept.as_deref(), &cond, note, request_id.as_deref()))
                .await
                .unwrap_or_else(|_| files::text(StatusCode::INTERNAL_SERVER_ERROR, "internal error", false))
        }
    };

    let fresh = |m: &Option<CopyMeta>| {
        m.as_ref()
            .is_some_and(|m| m.fetched + proxy.revalidate.as_secs() > unix(proxy.now()))
            && copy.is_file()
    };

    let _guard = proxy.stripe(&key).lock().await;
    if let Some(r) = proxy.remembered(&key) {
        drop(_guard);
        return if copy.is_file() && !removes_copy(r.status) {
            serve(OriginNote::Error).await
        } else {
            send_reply(&r, cond.head)
        };
    }
    let meta = read_meta(cfg, &rel);
    if fresh(&meta) {
        drop(_guard);
        return serve(OriginNote::Fresh).await;
    }
    let has_copy = copy.is_file();
    // The origin is asked for the canonical form of the path the copy is kept under (`/img/%61.png` asks for
    // `/img/a.png`): a request spelled differently cannot store other bytes under that copy.
    let url = proxy.origin_url(&canonical_path(&base), query.as_deref());
    let asked = ask(app, proxy, &url, &rel, meta.as_ref().filter(|_| has_copy)).await;
    drop(_guard);
    match asked {
        Asked::Stored => {
            proxy.forget(&key);
            serve(OriginNote::Fetched).await
        }
        Asked::NotModified => serve(OriginNote::Revalidated).await,
        Asked::NotFound => {
            let r = reply_of(StatusCode::NOT_FOUND, "not found");
            proxy.remember(&key, &r);
            send_reply(&r, cond.head)
        }
        Asked::Refused(r) => {
            proxy.remember(&key, &r);
            send_reply(&r, cond.head)
        }
        Asked::PassThrough(resp) => {
            let (parts, body) = resp.into_parts();
            let mut b = Response::builder().status(parts.status);
            for (k, v) in copy_headers(&parts.headers, false) {
                b = b.header(k, v);
            }
            let body = if cond.head {
                RespBody::empty()
            } else {
                RespBody::incoming(body)
            };
            b.body(body).expect("valid response")
        }
        Asked::Failed(r) => {
            proxy.remember(&key, &r);
            if has_copy && copy.is_file() {
                serve(OriginNote::Error).await
            } else {
                send_reply(&r, cond.head)
            }
        }
    }
}

/// Asks the origin for `rel` (conditionally when there is a copy with
/// validators) and stores the answer.
async fn ask(app: &'static App, proxy: &Proxy, url: &str, rel: &RelPath, meta: Option<&CopyMeta>) -> Asked {
    let cfg = app.cfg;
    let mut b = proxy.base_request(url, Method::GET);
    if let Some(m) = meta {
        if let Some(e) = &m.etag {
            b = b.header(header::IF_NONE_MATCH, e);
        }
        if let Some(l) = &m.last_modified {
            b = b.header(header::IF_MODIFIED_SINCE, l);
        }
    }
    let Ok(req) = b.body(Empty::<Bytes>::new()) else {
        return Asked::Failed(reply_of(StatusCode::BAD_GATEWAY, "bad origin request"));
    };
    let started = Instant::now();
    let resp = match tokio::time::timeout(proxy.timeout, proxy.client.request(req)).await {
        Err(_) => return Asked::Failed(origin_failed(app, rel, StatusCode::GATEWAY_TIMEOUT, "origin timed out")),
        Ok(Err(e)) => {
            let msg = format!("origin unreachable: {}", error_chain(&e));
            return Asked::Failed(origin_failed(app, rel, StatusCode::BAD_GATEWAY, &msg));
        }
        Ok(Ok(r)) => r,
    };
    let remaining = proxy.timeout.saturating_sub(started.elapsed());
    let status = resp.status();
    let validators = |h: &HeaderMap| {
        let get = |n| h.get(n).and_then(|v: &HeaderValue| v.to_str().ok()).map(str::to_string);
        (get(header::ETAG), get(header::LAST_MODIFIED))
    };
    match status {
        StatusCode::OK => {
            let too_large = resp
                .headers()
                .get(header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .is_some_and(|n| n > copy_limit(cfg));
            // min_free: no new copy while space is low (each distinct query would store one); passed through.
            let disk_low = app.engine().worker.as_ref().is_some_and(|w| w.disk().is_low());
            if too_large || disk_low || not_for_sharing(resp.headers()) {
                return Asked::PassThrough(resp);
            }
            let (etag, last_modified) = validators(resp.headers());
            let limited = Limited::new(resp.into_body(), copy_limit(cfg) as usize);
            let bytes = match tokio::time::timeout(remaining, limited.collect()).await {
                Err(_) => {
                    return Asked::Failed(origin_failed(app, rel, StatusCode::GATEWAY_TIMEOUT, "origin timed out"))
                }
                Ok(Err(e)) => {
                    let msg = format!("origin body: {e}");
                    return Asked::Failed(origin_failed(app, rel, StatusCode::BAD_GATEWAY, &msg));
                }
                Ok(Ok(c)) => c.to_bytes(),
            };
            let now = proxy.now();
            let rel2 = rel.clone();
            let stored = tokio::task::spawn_blocking(move || {
                store_copy(cfg, &rel2, &bytes)?;
                write_meta(
                    cfg,
                    &rel2,
                    &CopyMeta {
                        etag,
                        last_modified,
                        fetched: unix(now),
                    },
                )
            })
            .await;
            match stored {
                Ok(Ok(())) => Asked::Stored,
                Ok(Err(e)) => {
                    app.log.emit(Event::error(events::FS_ERROR).path(rel).err(&e));
                    Asked::Failed(reply_of(StatusCode::INTERNAL_SERVER_ERROR, "cannot store the original"))
                }
                Err(_) => Asked::Failed(reply_of(StatusCode::INTERNAL_SERVER_ERROR, "internal error")),
            }
        }
        StatusCode::NOT_MODIFIED if meta.is_some() => {
            let (etag, last_modified) = validators(resp.headers());
            let mut m = meta.cloned().unwrap_or_default();
            m.etag = etag.or(m.etag);
            m.last_modified = last_modified.or(m.last_modified);
            m.fetched = unix(proxy.now());
            if let Err(e) = write_meta(cfg, rel, &m) {
                app.log.emit(Event::error(events::FS_ERROR).path(rel).err(&e));
            }
            Asked::NotModified
        }
        StatusCode::NOT_FOUND => {
            let rel2 = rel.clone();
            let _ = tokio::task::spawn_blocking(move || remove_copy(app, &rel2)).await;
            Asked::NotFound
        }
        s if removes_copy(s) => {
            // The origin protects it now (or removed it for good): an older copy must never be served again.
            let rel2 = rel.clone();
            let _ = tokio::task::spawn_blocking(move || remove_copy(app, &rel2)).await;
            app.log.emit(
                Event::info(ORIGIN_ERROR)
                    .path(rel)
                    .field("status", s.as_u16() as u64)
                    .text(format!("{rel}: origin answered {s}; the copy was removed")),
            );
            Asked::Refused(origin_reply(resp, remaining).await)
        }
        _ => {
            // Anything else (redirects included) passes through, not stored.
            let Reply { headers, body, .. } = origin_reply(resp, remaining).await;
            // Redirects are normal for some origins: pass them through quietly.
            let ev = if status.is_redirection() {
                Event::debug(ORIGIN_ERROR)
            } else {
                Event::warn(ORIGIN_ERROR)
            };
            app.log.emit(
                ev.path(rel)
                    .field("status", status.as_u16() as u64)
                    .text(format!("{rel}: origin answered {status}")),
            );
            Asked::Failed(Reply { status, headers, body })
        }
    }
}

/// Origin answers after which no copy may be served: the image is gone or refused to everyone.
fn removes_copy(s: StatusCode) -> bool {
    matches!(
        s,
        StatusCode::NOT_FOUND | StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::GONE
    )
}

/// The origin's response as a reply to pass through: its headers and at most `ERROR_BODY_LIMIT` of its body.
async fn origin_reply(resp: Response<hyper::body::Incoming>, remaining: Duration) -> Reply {
    let status = resp.status();
    let headers = copy_headers(resp.headers(), true);
    let body = match tokio::time::timeout(remaining, Limited::new(resp.into_body(), ERROR_BODY_LIMIT).collect()).await {
        Ok(Ok(c)) => c.to_bytes(),
        _ => Bytes::new(),
    };
    Reply { status, headers, body }
}

fn error_chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut src = e.source();
    while let Some(x) = src {
        s.push_str(": ");
        s.push_str(&x.to_string());
        src = x.source();
    }
    s
}

fn origin_failed(app: &App, rel: &RelPath, status: StatusCode, msg: &str) -> Reply {
    app.log.emit(
        Event::warn(ORIGIN_ERROR)
            .path(rel)
            .field("status", status.as_u16() as u64)
            .err(msg),
    );
    reply_of(status, msg)
}

/// Writes the fetched original into `root` (atomically, modification time =
/// now so that its variants become stale). The same bytes again keep the
/// copy and its variants.
fn store_copy(cfg: &Config, rel: &RelPath, bytes: &[u8]) -> Result<(), Error> {
    let path = rel.source_path(&cfg.root);
    if let Ok(old) = std::fs::read(&path) {
        if old == bytes {
            return Ok(());
        }
    }
    let perms = Perms::cache(cfg)?;
    if let Some(dir) = path.parent() {
        perms::create_dir_all(dir, &perms)?;
    }
    perms::write_atomic(
        &path,
        AtomicWrite {
            bytes,
            perms,
            modified: Some(SystemTime::now()),
            on_retry: None,
        },
    )
}

/// The origin answered `404`: remove the copy, its validators, its variants,
/// marks and record.
fn remove_copy(app: &'static App, rel: &RelPath) {
    let cfg = app.cfg;
    let path = rel.source_path(&cfg.root);
    if let Err(e) = std::fs::remove_file(&path) {
        if e.kind() != std::io::ErrorKind::NotFound {
            app.log
                .emit(Event::error(events::FS_ERROR).path(rel).err(io_err(&path, e)));
        }
    }
    let _ = std::fs::remove_file(meta_path(cfg, rel));
    let eng = app.engine();
    if let Some(w) = &eng.worker {
        // The original is gone: `convert` removes the variants and the record.
        if let Err(e) = w.convert(rel) {
            app.log.emit(Event::error(events::FS_ERROR).path(rel).err(&e));
        }
    }
}

/// A request that is not an image we convert: forwarded unchanged (without
/// cookies and authorization), streamed back, not stored.
async fn pass_through(
    app: &App,
    proxy: &Proxy,
    req: Request<hyper::body::Incoming>,
    path: &str,
    query: Option<&str>,
) -> Response<RespBody> {
    let head = req.method() == Method::HEAD;
    let url = proxy.origin_url(path, query);
    let mut b = proxy.base_request(&url, req.method().clone());
    for name in [
        header::ACCEPT,
        header::ACCEPT_ENCODING,
        header::ACCEPT_LANGUAGE,
        header::IF_NONE_MATCH,
        header::IF_MODIFIED_SINCE,
        header::RANGE,
        header::IF_RANGE,
    ] {
        if let Some(v) = req.headers().get(&name) {
            b = b.header(name, v);
        }
    }
    let Ok(out) = b.body(Empty::<Bytes>::new()) else {
        return files::text(StatusCode::BAD_REQUEST, "bad request", head);
    };
    let resp = match tokio::time::timeout(proxy.timeout, proxy.client.request(out)).await {
        Err(_) => return files::text(StatusCode::GATEWAY_TIMEOUT, "origin timed out", head),
        Ok(Err(e)) => {
            app.log.emit(
                Event::warn(ORIGIN_ERROR)
                    .field("url", path.to_string())
                    .err(format!("origin unreachable: {}", error_chain(&e))),
            );
            return files::text(StatusCode::BAD_GATEWAY, "origin unreachable", head);
        }
        Ok(Ok(r)) => r,
    };
    let (parts, body) = resp.into_parts();
    let mut b = Response::builder().status(parts.status);
    for (k, v) in copy_headers(&parts.headers, false) {
        b = b.header(k, v);
    }
    b.body(if head {
        RespBody::empty()
    } else {
        RespBody::incoming(body)
    })
    .expect("valid response")
}

/// The largest original stored as a copy (it is read into memory): `max_size`,
/// or 64 MB when `max_size = "0"` (no limit for conversion). Larger ones pass through.
fn copy_limit(cfg: &Config) -> u64 {
    match cfg.max_size.0 {
        0 => 64 * 1024 * 1024,
        n => n,
    }
}

/// `Cache-Control: no-store` or `private` from the origin: the image is for this visitor only (a
/// captcha, a per-user picture). It is passed through, never copied, converted or served to others.
fn not_for_sharing(h: &http::HeaderMap) -> bool {
    h.get_all(header::CACHE_CONTROL).iter().any(|v| {
        v.to_str().unwrap_or("").split(',').any(|d| {
            let d = d.trim().split('=').next().unwrap_or("").trim();
            d.eq_ignore_ascii_case("no-store") || d.eq_ignore_ascii_case("private")
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_and_no_store_replies_are_not_shared() {
        let h = |v: &str| {
            let mut m = http::HeaderMap::new();
            m.insert(header::CACHE_CONTROL, v.parse().unwrap());
            m
        };
        assert!(not_for_sharing(&h("no-store")));
        assert!(not_for_sharing(&h("max-age=0, Private")));
        assert!(not_for_sharing(&h("private=\"set-cookie\"")));
        assert!(!not_for_sharing(&h("public, max-age=600")));
        assert!(!not_for_sharing(&h("no-cache")));
        assert!(!not_for_sharing(&http::HeaderMap::new()));
    }

    #[test]
    fn hop_by_hop_headers_are_dropped() {
        let mut h = HeaderMap::new();
        h.insert(header::CONNECTION, HeaderValue::from_static("close"));
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html"));
        h.insert(header::CONTENT_LENGTH, HeaderValue::from_static("3"));
        let c = copy_headers(&h, true);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].0, header::CONTENT_TYPE);
    }
}
