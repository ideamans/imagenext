//! Edge cases over real HTTP that tests/http.rs leaves out: paths, Accept,
//! validators, unknown or stale caches, low disk space, a UNIX socket, and in
//! proxy mode the refusals, redirects, large and broken origin answers.
//! Conversions are awaited through the pool; proxy time is injected.

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use http::{HeaderMap, Request, Response, StatusCode};
use http_body_util::{BodyExt, Empty, Full};
use hyper_util::client::legacy::Client;
use hyper_util::rt::{TokioExecutor, TokioIo};
use imagenext_core::config::Listen;
use imagenext_core::log::{LogFormat, LogLevel};
use imagenext_core::{Config, Form, Logger, Platform};
use imagenext_server::app::App;
use imagenext_server::net::Bound;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const CHROME: &str = "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../imagenext-codec/testdata")
}

struct Server {
    app: &'static App,
    base: String,
    root: PathBuf,
    cache: PathBuf,
    dir: PathBuf,
    _keep: Option<tempfile::TempDir>,
    lines: Arc<Mutex<Vec<String>>>,
}

/// Starts an app on `dir` with exactly `toml` (plus `listen`).
async fn start_raw(dir: &Path, toml: &str) -> Server {
    let text = format!("listen = \"127.0.0.1:0\"\nrecords_map_size_mb = 16\n{toml}");
    let cfg = Config::parse(Form::Server, &text, dir, &Platform::current()).unwrap();
    let (root, cache) = (cfg.root.clone(), cfg.cache_dir.clone());
    let (log, lines) = Logger::memory("server", LogLevel::Debug, LogFormat::Json);
    let app = App::start(cfg, log).unwrap();
    let bound = Bound::new(&Listen::Tcp("127.0.0.1:0".into())).await.unwrap();
    let addr = bound.local_addr().unwrap();
    tokio::spawn(bound.serve(app, std::future::pending()));
    Server {
        app,
        base: format!("http://{addr}"),
        root,
        cache,
        dir: dir.to_path_buf(),
        _keep: None,
        lines,
    }
}

const LOCAL: &str = "root = \"html\"\ncache_dir = \"cache\"\nstate_dir = \"state\"\nmin_free = \"0\"\n";

async fn start(dir: tempfile::TempDir, toml: &str) -> Server {
    let mut s = start_raw(dir.path(), toml).await;
    s._keep = Some(dir);
    s
}

fn site() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("html");
    std::fs::create_dir_all(root.join("img")).unwrap();
    std::fs::copy(fixtures().join("photo-like.jpg"), root.join("img/photo.jpg")).unwrap();
    std::fs::write(root.join("style.css"), "body{}").unwrap();
    dir
}

struct Got {
    status: StatusCode,
    headers: HeaderMap,
    body: Bytes,
}

impl Got {
    fn h(&self, name: &str) -> &str {
        self.headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("")
    }
}

async fn request(method: &str, url: &str, headers: &[(&str, &str)]) -> Got {
    let client: Client<_, Empty<Bytes>> = Client::builder(TokioExecutor::new()).build_http();
    let mut b = Request::builder().method(method).uri(url);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let resp = client.request(b.body(Empty::new()).unwrap()).await.unwrap();
    let (parts, body) = resp.into_parts();
    Got {
        status: parts.status,
        headers: parts.headers,
        body: body.collect().await.map(|c| c.to_bytes()).unwrap_or_default(),
    }
}

async fn get(url: &str, accept: &str) -> Got {
    request("GET", url, &[("accept", accept)]).await
}

async fn converted(s: &Server, n: u64) {
    let app = s.app;
    tokio::time::timeout(
        Duration::from_secs(60),
        tokio::task::spawn_blocking(move || app.pool().unwrap().wait_done(n)),
    )
    .await
    .expect("conversion within 60s")
    .unwrap();
}

fn logged(s: &Server, what: &str) -> bool {
    s.lines.lock().unwrap().iter().any(|l| l.contains(what))
}

// ---------------------------------------------------------------- local mode

#[tokio::test(flavor = "multi_thread")]
async fn paths_that_are_refused_or_hidden() {
    let s = start(site(), LOCAL).await;
    let b = &s.base;
    for bad in [
        "/img/%2e%2e/%2e%2e/etc/passwd.jpg",
        "/img/..%2fphoto.jpg",
        "/img/%5c..%5cphoto.jpg",
        "/img/a%5cb.jpg",
        "/img/%ff.jpg",
        "/img/%0a.jpg",
        "/img/a*b.jpg",
        "/img/.",
    ] {
        assert_eq!(get(&format!("{b}{bad}"), CHROME).await.status, 400, "{bad}");
    }
    // `//` and an encoded name are the same file.
    assert_eq!(get(&format!("{b}//img//photo.jpg"), CHROME).await.status, 200);
    assert_eq!(get(&format!("{b}/img/ph%6fto.jpg"), CHROME).await.status, 200);
    // Hidden files and directories are never served, images or not.
    std::fs::create_dir_all(s.root.join(".git")).unwrap();
    std::fs::copy(fixtures().join("photo-like.jpg"), s.root.join(".git/a.jpg")).unwrap();
    std::fs::copy(fixtures().join("photo-like.jpg"), s.root.join("img/.b.jpg")).unwrap();
    std::fs::write(s.root.join("img/.env"), "SECRET=1").unwrap();
    for hidden in ["/.git/a.jpg", "/img/.b.jpg", "/img/.env", "/.git/"] {
        assert_eq!(get(&format!("{b}{hidden}"), CHROME).await.status, 404, "{hidden}");
    }
    // A symlink out of the root is not followed for other files.
    #[cfg(unix)]
    {
        let outside = s.dir.join("outside.txt");
        std::fs::write(&outside, "outside").unwrap();
        std::os::unix::fs::symlink(&outside, s.root.join("link.txt")).unwrap();
        assert_eq!(get(&format!("{b}/link.txt"), "*/*").await.status, 404);
        // One inside the root is.
        std::os::unix::fs::symlink(s.root.join("style.css"), s.root.join("alias.css")).unwrap();
        let a = get(&format!("{b}/alias.css"), "*/*").await;
        assert_eq!(a.status, 200);
        assert_eq!(a.h("content-type"), "text/css; charset=utf-8");
        // One inside the root that resolves into a hidden directory is not.
        std::os::unix::fs::symlink(s.root.join(".git"), s.root.join("repo")).unwrap();
        std::fs::write(s.root.join(".git/config"), "[core]").unwrap();
        assert_eq!(get(&format!("{b}/repo/config"), "*/*").await.status, 404);
    }
    // Names Windows resolves to another file than they spell: a short name (`GIT~1` is `.git`), a trailing
    // dot or space, a device. Refused on Windows; ordinary names elsewhere.
    #[cfg(windows)]
    for alias in [
        "/GIT~1/config",
        "/GIT~1/a.jpg",
        "/CON.png",
        "/img/photo.jpg.",
        "/img/nul.jpg",
        "/img/photo.jpg%20",
    ] {
        assert_eq!(get(&format!("{b}{alias}"), "*/*").await.status, 400, "{alias}");
    }
    // HEAD of a refused path: no body.
    let h = request("HEAD", &format!("{b}/img/%2e%2e/x.jpg"), &[]).await;
    assert_eq!(h.status, 400);
    assert!(h.body.is_empty());
}

/// `cache_dir` and `state_dir` inside the root are never served directly.
#[tokio::test(flavor = "multi_thread")]
async fn cache_and_state_inside_the_root_are_not_served() {
    let s = start(
        site(),
        "root = \"html\"\ncache_dir = \"html/imagenext\"\nstate_dir = \"html/state\"\nmin_free = \"0\"\n",
    )
    .await;
    let url = format!("{}/img/photo.jpg", s.base);
    get(&url, CHROME).await;
    converted(&s, 1).await;
    assert!(s.cache.join("img/photo.jpg.webp").is_file());
    assert_eq!(get(&url, CHROME).await.h("content-type"), "image/webp");
    for p in [
        "/imagenext/img/photo.jpg.webp",
        "/state/settings",
        "/state/effective.toml",
    ] {
        assert_eq!(get(&format!("{}{p}", s.base), "*/*").await.status, 404, "{p}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn accept_negotiation() {
    let s = start(site(), LOCAL).await;
    let url = format!("{}/img/photo.jpg", s.base);
    get(&url, CHROME).await;
    converted(&s, 1).await;
    let ct = |a: Option<&'static str>| {
        let url = url.clone();
        async move {
            let h: Vec<(&str, &str)> = a.map(|a| vec![("accept", a)]).unwrap_or_default();
            let g = request("GET", &url, &h).await;
            (g.h("content-type").to_string(), g.h("vary").to_string())
        }
    };
    assert_eq!(ct(Some("image/webp")).await.0, "image/webp");
    assert_eq!(
        ct(Some("IMAGE/WEBP")).await.0,
        "image/webp",
        "media types are case-insensitive"
    );
    assert_eq!(ct(Some("image/webp;q=0, */*")).await.0, "image/jpeg", "q=0 refuses");
    assert_eq!(
        ct(Some("*/*")).await.0,
        "image/jpeg",
        "a wildcard is not an explicit WebP"
    );
    assert_eq!(ct(Some("image/*")).await.0, "image/jpeg");
    let (t, vary) = ct(None).await;
    assert_eq!(t, "image/jpeg");
    assert_eq!(vary, "Accept", "the answer depends on Accept even without one");
}

#[tokio::test(flavor = "multi_thread")]
async fn validators_of_a_variant() {
    let s = start(site(), LOCAL).await;
    let url = format!("{}/img/photo.jpg", s.base);
    get(&url, CHROME).await;
    converted(&s, 1).await;
    let v = get(&url, CHROME).await;
    assert_eq!(v.h("content-type"), "image/webp");
    let tag = v.h("etag").to_string();
    let len = v.body.len();
    // The variant's own validators: a 304 for the variant, not for the original.
    let nm = request("GET", &url, &[("accept", CHROME), ("if-none-match", &tag)]).await;
    assert_eq!(nm.status, 304);
    assert_eq!(nm.h("vary"), "Accept");
    let other = request("GET", &url, &[("accept", "image/jpeg"), ("if-none-match", &tag)]).await;
    assert_eq!(other.status, 200, "the original has another tag");
    // If-Range with the current tag: the part; HEAD of a part has no body.
    let part = request(
        "GET",
        &url,
        &[("accept", CHROME), ("range", "bytes=0-9"), ("if-range", &tag)],
    )
    .await;
    assert_eq!(part.status, 206);
    assert_eq!(part.h("content-range"), format!("bytes 0-9/{len}"));
    assert_eq!(&part.body[..], &v.body[..10]);
    let head = request("HEAD", &url, &[("accept", CHROME), ("range", "bytes=0-9")]).await;
    assert_eq!(head.status, 206);
    assert!(head.body.is_empty());
    let head304 = request("HEAD", &url, &[("accept", CHROME), ("if-none-match", &tag)]).await;
    assert_eq!(head304.status, 304);
}

/// The record says there is a variant, but the file was deleted (or is
/// older): the original is served and converted again.
#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_variant_behind_a_record() {
    let s = start(site(), &format!("{LOCAL}debug_header = true\n")).await;
    let url = format!("{}/img/photo.jpg", s.base);
    get(&url, CHROME).await;
    converted(&s, 1).await;
    std::fs::remove_file(s.cache.join("img/photo.jpg.webp")).unwrap();
    let g = request("GET", &url, &[("accept", CHROME), ("x-request-id", "req-42")]).await;
    assert_eq!(g.h("content-type"), "image/jpeg");
    assert_eq!(g.h("x-imagenext"), "original; reason=not-converted-yet; converting");
    converted(&s, 2).await;
    assert_eq!(get(&url, CHROME).await.h("content-type"), "image/webp");
    assert!(logged(&s, "\"request_id\":\"req-42\""), "{:?}", s.lines.lock().unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn no_debug_header_unless_asked() {
    let s = start(site(), LOCAL).await;
    let g = get(&format!("{}/img/photo.jpg", s.base), CHROME).await;
    assert_eq!(g.status, 200);
    assert!(g.headers.get("x-imagenext").is_none());
    assert!(
        g.headers.get("x-imagenext-decision").is_none(),
        "internal header removed"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn low_disk_space_serves_originals_and_converts_nothing() {
    let s = start(
        site(),
        "root = \"html\"\ncache_dir = \"cache\"\nstate_dir = \"state\"\nmin_free = \"100000GB\"\ndebug_header = true\n",
    )
    .await;
    let g = get(&format!("{}/img/photo.jpg", s.base), CHROME).await;
    assert_eq!(g.h("content-type"), "image/jpeg");
    assert_eq!(g.h("x-imagenext"), "original; reason=not-converted-yet; disk-low");
    assert!(logged(&s, "disk.low"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_cache_layout_serves_originals() {
    let dir = site();
    let state = dir.path().join("state");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("settings"),
        format!(
            "layout = 999\nconversion = x\ncache_dir = {}\n",
            dir.path().join("cache").display()
        ),
    )
    .unwrap();
    let s = start(dir, &format!("{LOCAL}debug_header = true\n")).await;
    let url = format!("{}/img/photo.jpg", s.base);
    let g = get(&url, CHROME).await;
    assert_eq!(g.h("content-type"), "image/jpeg");
    assert_eq!(g.h("x-imagenext"), "original; reason=cache-layout");
    let health = get(&format!("{}/_imagenext/health", s.base), "*/*").await;
    assert_eq!(health.status, 503);
    let text = String::from_utf8_lossy(&health.body).to_string();
    assert!(text.contains("cache:"), "{text}");
    let head = request("HEAD", &format!("{}/_imagenext/health", s.base), &[]).await;
    assert_eq!(head.status, 503);
    assert!(head.body.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn health_reports_a_missing_cache() {
    let s = start(site(), LOCAL).await;
    std::fs::remove_dir_all(&s.cache).unwrap();
    let h = get(&format!("{}/_imagenext/health", s.base), "*/*").await;
    assert_eq!(h.status, 503);
    assert!(String::from_utf8_lossy(&h.body).contains("is missing"));
}

/// A cache built with other conversion settings is reset at start.
#[tokio::test(flavor = "multi_thread")]
async fn other_conversion_settings_reset_the_cache_at_start() {
    let dir = site();
    let p = dir.path().to_path_buf();
    let a = start_raw(&p, &format!("{LOCAL}records = \"off\"\n")).await;
    get(&format!("{}/img/photo.jpg", a.base), CHROME).await;
    converted(&a, 1).await;
    assert!(a.cache.join("img/photo.jpg.webp").is_file());
    let b = start_raw(&p, &format!("{LOCAL}records = \"off\"\n[webp]\nquality = 40\n")).await;
    assert!(!b.cache.join("img/photo.jpg.webp").exists(), "the old variant is gone");
    assert!(
        logged(&b, "\"event\":\"config.stale\",\"form\":\"server\",\"removed\":1"),
        "{:?}",
        b.lines.lock().unwrap()
    );
    drop(dir);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_unix_socket() {
    let dir = site();
    let sock = dir.path().join("s.sock");
    // A stale socket file from an earlier run is replaced.
    drop(std::os::unix::net::UnixListener::bind(&sock).unwrap());
    let cfg = Config::parse(
        Form::Server,
        &format!("listen = \"unix:{}\"\n{LOCAL}", sock.display()),
        dir.path(),
        &Platform::current(),
    )
    .unwrap();
    let listen = cfg.server.as_ref().unwrap().listen.clone();
    let app = App::start(cfg, Logger::null()).unwrap();
    let bound = Bound::new(&listen).await.unwrap();
    assert!(bound.local_addr().is_none());
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777, 0o660);
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let served = tokio::spawn(bound.serve(app, async move {
        let _ = stop_rx.await;
    }));
    let mut s = tokio::net::UnixStream::connect(&sock).await.unwrap();
    s.write_all(b"GET /style.css HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    assert!(out.starts_with("HTTP/1.1 200"), "{out}");
    assert!(out.ends_with("body{}"), "{out}");
    stop_tx.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), served)
        .await
        .unwrap()
        .unwrap();
    assert!(!sock.exists(), "the socket is removed on stop");
}

// ---------------------------------------------------------------- proxy mode

/// Body, ETag, Last-Modified.
type Stored = (Bytes, Option<String>, Option<String>);

#[derive(Default)]
struct OriginState {
    status: AtomicU16,
    hits: AtomicUsize,
    seen: Mutex<Vec<HashMap<String, String>>>,
    /// path → (body, etag, last-modified)
    files: Mutex<HashMap<String, Stored>>,
    delay_ms: AtomicU64,
}

impl OriginState {
    fn put(&self, path: &str, body: Vec<u8>, etag: Option<&str>, lm: Option<&str>) {
        self.files.lock().unwrap().insert(
            path.to_string(),
            (
                Bytes::from(body),
                etag.map(|e| format!("\"{e}\"")),
                lm.map(String::from),
            ),
        );
    }
    fn last(&self) -> HashMap<String, String> {
        self.seen.lock().unwrap().last().cloned().unwrap_or_default()
    }
    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

async fn origin() -> (Arc<OriginState>, SocketAddr) {
    let state = Arc::new(OriginState::default());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let st = state.clone();
    tokio::spawn(async move {
        loop {
            let (s, _) = l.accept().await.unwrap();
            let st = st.clone();
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                    let st = st.clone();
                    async move { Ok::<_, Infallible>(answer(&st, req).await) }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(s), svc)
                    .await;
            });
        }
    });
    (state, addr)
}

async fn answer(st: &OriginState, req: Request<hyper::body::Incoming>) -> Response<Full<Bytes>> {
    st.hits.fetch_add(1, Ordering::SeqCst);
    let mut seen: HashMap<String, String> = req
        .headers()
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();
    seen.insert(":path".into(), req.uri().path_and_query().unwrap().to_string());
    seen.insert(":method".into(), req.method().to_string());
    st.seen.lock().unwrap().push(seen);
    // `delay_ms` slows every path; paths starting with `/slow` always take 700 ms.
    let d = if req.uri().path().starts_with("/slow") {
        700
    } else {
        st.delay_ms.load(Ordering::SeqCst)
    };
    if d > 0 {
        tokio::time::sleep(Duration::from_millis(d)).await;
    }
    let status = st.status.load(Ordering::SeqCst);
    if status != 0 {
        return Response::builder()
            .status(status)
            .header("content-type", "text/plain")
            .header("location", "/elsewhere.jpg")
            .header("connection", "keep-alive")
            .header("set-cookie", "sess=first-client")
            .body(Full::new(Bytes::from("origin says no")))
            .unwrap();
    }
    let key = req.uri().path_and_query().unwrap().to_string();
    let Some((body, etag, lm)) = st.files.lock().unwrap().get(&key).cloned() else {
        return Response::builder().status(404).body(Full::new(Bytes::new())).unwrap();
    };
    let inm = req.headers().get("if-none-match").and_then(|v| v.to_str().ok());
    let ims = req.headers().get("if-modified-since").and_then(|v| v.to_str().ok());
    if (etag.is_some() && inm == etag.as_deref()) || (etag.is_none() && lm.is_some() && ims == lm.as_deref()) {
        return Response::builder().status(304).body(Full::new(Bytes::new())).unwrap();
    }
    let mut b = Response::builder().header("content-type", "application/octet-stream");
    if let Some(e) = etag {
        b = b.header("etag", e);
    }
    if let Some(l) = lm {
        b = b.header("last-modified", l);
    }
    b.body(Full::new(body)).unwrap()
}

/// An origin speaking raw HTTP: `reply` is written after the request head.
async fn raw_origin(reply: &'static [u8], then_wait: bool) -> SocketAddr {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf).await;
                let _ = s.write_all(reply).await;
                if then_wait {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
            });
        }
    });
    addr
}

struct Clock(Arc<AtomicU64>);

impl Clock {
    fn install(s: &Server) -> Clock {
        let offset = Arc::new(AtomicU64::new(0));
        let o = offset.clone();
        let start = SystemTime::now();
        s.app
            .proxy
            .as_ref()
            .unwrap()
            .set_clock(Arc::new(move || start + Duration::from_secs(o.load(Ordering::SeqCst))));
        Clock(offset)
    }
    fn advance(&self, secs: u64) {
        self.0.fetch_add(secs, Ordering::SeqCst);
    }
}

/// Proxy mode; `extra` may override `error_cache` and `min_free`.
async fn proxy(origin: SocketAddr, extra: &str) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let error_cache = if extra.contains("error_cache") {
        ""
    } else {
        "error_cache = \"10s\"\n"
    };
    let min_free = if extra.contains("min_free") {
        ""
    } else {
        "min_free = \"0\"\n"
    };
    start(
        dir,
        &format!(
            "origin = \"http://{origin}\"\nroot = \"originals\"\ncache_dir = \"cache\"\nstate_dir = \"state\"\nrevalidate = \"1h\"\n{error_cache}origin_timeout = \"1s\"\n{min_free}debug_header = true\n{extra}"
        ),
    )
    .await
}

fn jpg() -> Vec<u8> {
    std::fs::read(fixtures().join("photo-like.jpg")).unwrap()
}

/// 401 and 410 remove the copy as 403 and 404 do, and are remembered.
#[tokio::test(flavor = "multi_thread")]
async fn proxy_refusals_remove_the_copy() {
    for status in [401u16, 410, 404] {
        let (o, addr) = origin().await;
        o.put("/a.jpg", jpg(), Some("v1"), None);
        let s = proxy(addr, "").await;
        let clock = Clock::install(&s);
        let url = format!("{}/a.jpg", s.base);
        assert_eq!(get(&url, CHROME).await.status, 200);
        converted(&s, 1).await;
        assert!(s.cache.join("a.jpg.webp").is_file());
        if status == 404 {
            o.files.lock().unwrap().clear();
        } else {
            o.status.store(status, Ordering::SeqCst);
        }
        clock.advance(3601);
        let r = get(&url, CHROME).await;
        assert_eq!(r.status.as_u16(), status);
        assert!(!s.root.join("a.jpg").exists(), "{status}: copy removed");
        assert!(!s.cache.join("a.jpg.webp").exists(), "{status}: variant removed");
        assert!(
            !s.dir.join("state/origin/a.jpg.json").exists(),
            "{status}: validators removed"
        );
        let hits = o.hits();
        let again = request("HEAD", &url, &[("accept", CHROME)]).await;
        assert_eq!(again.status.as_u16(), status);
        assert!(again.body.is_empty());
        assert_eq!(o.hits(), hits, "{status}: remembered for error_cache");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn proxy_remembered_error_with_a_copy_serves_the_copy() {
    let (o, addr) = origin().await;
    o.put("/a.jpg", jpg(), Some("v1"), None);
    let s = proxy(addr, "").await;
    let clock = Clock::install(&s);
    let url = format!("{}/a.jpg", s.base);
    get(&url, "image/jpeg").await;
    o.status.store(503, Ordering::SeqCst);
    clock.advance(3601);
    let first = get(&url, "image/jpeg").await;
    assert_eq!(first.status, 200);
    assert_eq!(
        first.h("x-imagenext"),
        "original; reason=not-converted-yet; converting; origin=error"
    );
    let hits = o.hits();
    let second = get(&url, "image/jpeg").await;
    assert_eq!(second.status, 200);
    assert!(second.h("x-imagenext").ends_with("origin=error"));
    assert_eq!(o.hits(), hits, "the error is remembered");
    assert!(logged(&s, "origin.error"));
}

/// A remembered refusal is replayed to other clients without the cookies the origin set for the first one.
#[tokio::test(flavor = "multi_thread")]
async fn proxy_remembered_replies_drop_cookies() {
    let (o, addr) = origin().await;
    o.status.store(403, Ordering::SeqCst);
    let s = proxy(addr, "").await;
    let url = format!("{}/a.jpg", s.base);
    let first = get(&url, CHROME).await;
    assert_eq!(
        (first.status.as_u16(), first.h("set-cookie")),
        (403, "sess=first-client")
    );
    let second = get(&url, CHROME).await;
    assert_eq!(o.hits(), 1, "remembered");
    assert_eq!((second.status.as_u16(), second.h("set-cookie")), (403, ""));
}

/// The origin is asked for the canonical path of the copy: `/img/%61.jpg` cannot store other bytes under
/// `/img/a.jpg`, and a decoded `{q}` (the query separator of cache paths) is refused.
#[tokio::test(flavor = "multi_thread")]
async fn proxy_asks_the_origin_for_the_canonical_path() {
    let (o, addr) = origin().await;
    o.put("/img/a.jpg", jpg(), Some("v1"), None);
    o.put("/img/my%20photo.jpg", jpg(), Some("v1"), None);
    let s = proxy(addr, "").await;
    assert_eq!(get(&format!("{}/img/%61.jpg", s.base), CHROME).await.status, 200);
    assert_eq!(o.last()[":path"], "/img/a.jpg");
    assert_eq!(
        get(&format!("{}/img//my%20photo.jpg", s.base), CHROME).await.status,
        200
    );
    assert_eq!(o.last()[":path"], "/img/my%20photo.jpg");
    let hits = o.hits();
    let r = get(&format!("{}/img/a.jpg%7Bq%7D/v=1__x.jpg", s.base), CHROME).await;
    assert_eq!(r.status, 400);
    assert_eq!(o.hits(), hits);
}

/// min_free: no new copies while space is low (each distinct query would store one); the origin's answer passes.
#[tokio::test(flavor = "multi_thread")]
async fn proxy_stores_no_copy_while_space_is_low() {
    let (o, addr) = origin().await;
    o.put("/a.jpg", jpg(), Some("v1"), None);
    o.put("/a.jpg?n=2", jpg(), Some("v1"), None);
    let s = proxy(addr, "min_free = \"1000000GB\"\n").await;
    // The first image request checks the space (min_free is checked once every 100 image requests).
    assert_eq!(get(&format!("{}/a.jpg", s.base), "image/jpeg").await.status, 200);
    let r = get(&format!("{}/a.jpg?n=2", s.base), "image/jpeg").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.body.len(), jpg().len());
    assert!(!s.root.join("a.jpg{q}").exists(), "no copy stored for the query");
}

#[tokio::test(flavor = "multi_thread")]
async fn proxy_without_error_cache_asks_every_time() {
    let (o, addr) = origin().await;
    o.status.store(500, Ordering::SeqCst);
    let s = proxy(addr, "error_cache = \"0\"\n").await;
    let url = format!("{}/a.jpg", s.base);
    assert_eq!(get(&url, CHROME).await.status, 500);
    assert_eq!(get(&url, CHROME).await.status, 500);
    assert_eq!(o.hits(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn proxy_redirects_pass_through_quietly() {
    let (o, addr) = origin().await;
    o.status.store(301, Ordering::SeqCst);
    let s = proxy(addr, "").await;
    let r = get(&format!("{}/a.jpg", s.base), CHROME).await;
    assert_eq!(r.status, 301);
    assert_eq!(r.h("location"), "/elsewhere.jpg");
    assert_eq!(r.h("connection"), "", "hop-by-hop headers are not passed");
    assert!(!s.root.join("a.jpg").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn proxy_revalidates_with_last_modified_only() {
    let (o, addr) = origin().await;
    let lm = "Wed, 01 Jan 2025 00:00:00 GMT";
    o.put("/a.jpg", jpg(), None, Some(lm));
    let s = proxy(addr, "").await;
    let clock = Clock::install(&s);
    let url = format!("{}/a.jpg", s.base);
    get(&url, "image/jpeg").await;
    clock.advance(3601);
    let r = get(&url, "image/jpeg").await;
    assert!(
        r.h("x-imagenext").ends_with("origin=revalidated"),
        "{}",
        r.h("x-imagenext")
    );
    let seen = o.last();
    assert_eq!(seen.get("if-modified-since").map(String::as_str), Some(lm));
    assert!(!seen.contains_key("if-none-match"));
    let meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(s.dir.join("state/origin/a.jpg.json")).unwrap()).unwrap();
    assert_eq!(meta["last_modified"], lm);
}

/// An original larger than `max_size` is passed through, not stored.
#[tokio::test(flavor = "multi_thread")]
async fn proxy_large_originals_pass_through() {
    let (o, addr) = origin().await;
    let body = jpg();
    o.put("/big.jpg", body.clone(), Some("b"), None);
    let s = proxy(addr, "min_size = \"0\"\nmax_size = \"1KB\"\n").await;
    let url = format!("{}/big.jpg", s.base);
    let r = get(&url, CHROME).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.body.len(), body.len());
    assert_eq!(r.h("etag"), "\"b\"");
    assert!(!s.root.join("big.jpg").exists());
    let h = request("HEAD", &url, &[("accept", CHROME)]).await;
    assert_eq!(h.status, 200);
    assert!(h.body.is_empty());
}

/// A copy is fetched under its own lock: slow fetches of other images never delay it (D-07), concurrent
/// requests for one image ask the origin once, and the lock table empties afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn proxy_slow_images_do_not_delay_others() {
    let (o, addr) = origin().await;
    o.put("/a.jpg", jpg(), Some("a"), None);
    o.put("/b.jpg", jpg(), Some("b"), None);
    for i in 0..128 {
        o.put(&format!("/slow{i}.jpg"), jpg(), None, None);
    }
    let s = proxy(addr, "min_size = \"0\"\n").await;
    assert_eq!(get(&format!("{}/a.jpg", s.base), CHROME).await.status, 200);
    let slow: Vec<_> = (0..128)
        .map(|i| tokio::spawn(get_owned(format!("{}/slow{i}.jpg", s.base))))
        .collect();
    tokio::time::sleep(Duration::from_millis(150)).await; // the slow fetches are under way
    let t = Instant::now();
    assert_eq!(
        get(&format!("{}/a.jpg", s.base), CHROME).await.status,
        200,
        "a fresh copy"
    );
    assert_eq!(
        get(&format!("{}/b.jpg", s.base), CHROME).await.status,
        200,
        "a first fetch"
    );
    assert!(t.elapsed() < Duration::from_millis(400), "waited {:?}", t.elapsed());
    for h in slow {
        assert_eq!(h.await.unwrap(), 200);
    }
    // Concurrent requests for one image not copied yet: the others wait for the first fetch and serve its copy.
    o.put("/slow-once.jpg", jpg(), None, None);
    let before = o.hits();
    let same: Vec<_> = (0..16)
        .map(|_| tokio::spawn(get_owned(format!("{}/slow-once.jpg", s.base))))
        .collect();
    for h in same {
        assert_eq!(h.await.unwrap(), 200);
    }
    assert_eq!(o.hits() - before, 1, "one fetch");
    assert_eq!(
        s.app.proxy.as_ref().unwrap().inflight_len(),
        0,
        "the lock table empties"
    );
}

async fn get_owned(url: String) -> u16 {
    get(&url, CHROME).await.status.as_u16()
}

/// A body larger than one write part is stored whole, byte for byte (D-06: written as it arrives).
#[tokio::test(flavor = "multi_thread")]
async fn proxy_stores_a_large_body_in_parts() {
    let (o, addr) = origin().await;
    let mut body = jpg();
    body.extend((0..3 * 1024 * 1024 + 123).map(|i| (i % 251) as u8)); // after EOI: ignored by decoders
    o.put("/large.jpg", body.clone(), Some("l"), None);
    let s = proxy(addr, "min_size = \"0\"\n").await;
    let r = get(&format!("{}/large.jpg", s.base), "*/*").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.body.len(), body.len());
    assert!(
        std::fs::read(s.root.join("large.jpg")).unwrap() == body,
        "the copy is byte for byte"
    );
    let left: Vec<_> = std::fs::read_dir(&s.root)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".tmp"))
        .collect();
    assert!(left.is_empty(), "no temporary file left: {left:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn proxy_pass_through_of_other_requests() {
    let (o, addr) = origin().await;
    // Not an image: 404 without asking the origin (D-19).
    o.put("/app.js", b"js".to_vec(), Some("j"), None);
    let s = proxy(addr, "exclude = [\"raw/**\"]\n").await;
    let hits = o.hits();
    assert_eq!(get(&format!("{}/app.js", s.base), "*/*").await.status, 404);
    assert_eq!(o.hits(), hits);
    // An image we do not convert (exclude) is relayed unchanged, without the visitor's credentials.
    o.put("/raw/a.jpg", b"js".to_vec(), Some("j"), None);
    let url = format!("{}/raw/a.jpg", s.base);
    let r = request(
        "GET",
        &url,
        &[
            ("accept", "*/*"),
            ("range", "bytes=0-0"),
            ("cookie", "s=1"),
            ("authorization", "Bearer x"),
            ("accept-language", "ja"),
        ],
    )
    .await;
    assert_eq!(r.status, 200);
    assert_eq!(&r.body[..], b"js");
    let seen = o.last();
    assert_eq!(seen.get("range").map(String::as_str), Some("bytes=0-0"));
    assert_eq!(seen.get("accept-language").map(String::as_str), Some("ja"));
    assert!(!seen.contains_key("cookie") && !seen.contains_key("authorization"));
    let head = request("HEAD", &url, &[]).await;
    assert!(head.body.is_empty());
    assert_eq!(o.last().get(":method").map(String::as_str), Some("HEAD"));
    // A hidden image path is not one we store: the origin answers it.
    assert_eq!(get(&format!("{}/.well-known/a.jpg", s.base), CHROME).await.status, 404);
    assert_eq!(o.last().get(":path").map(String::as_str), Some("/.well-known/a.jpg"));
    // POST is refused before the origin.
    let hits = o.hits();
    assert_eq!(request("POST", &url, &[]).await.status, 405);
    assert_eq!(o.hits(), hits);
    // The origin is slow: 504; down: 502.
    o.delay_ms.store(2500, Ordering::SeqCst);
    assert_eq!(get(&url, "*/*").await.status, 504);
    o.delay_ms.store(0, Ordering::SeqCst);
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap();
    let down = proxy(closed, "exclude = [\"raw/**\"]\n").await;
    let r = get(&format!("{}/raw/a.jpg", down.base), "*/*").await;
    assert_eq!(r.status, 502);
    assert!(logged(&down, "origin unreachable"));
}

/// The origin's body breaks off, or stops in the middle: no copy is stored.
#[tokio::test(flavor = "multi_thread")]
async fn proxy_broken_and_stalled_bodies() {
    let cut = raw_origin(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nabc", false).await;
    let s = proxy(cut, "").await;
    let r = get(&format!("{}/a.jpg", s.base), CHROME).await;
    assert_eq!(r.status, 502);
    assert!(String::from_utf8_lossy(&r.body).contains("origin body"));
    assert!(!s.root.join("a.jpg").exists());

    let stall = raw_origin(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nabc", true).await;
    let s = proxy(stall, "").await;
    let r = get(&format!("{}/a.jpg", s.base), CHROME).await;
    assert_eq!(r.status, 504);
    assert!(!s.root.join("a.jpg").exists());
}

/// The copy cannot be written: 500, nothing served from a half-written file.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn proxy_cannot_store_the_copy() {
    if imagenext_core::perms::is_root() {
        return; // root writes anyway
    }
    use std::os::unix::fs::PermissionsExt;
    let (o, addr) = origin().await;
    o.put("/a.jpg", jpg(), Some("v1"), None);
    let s = proxy(addr, "").await;
    std::fs::set_permissions(&s.root, std::fs::Permissions::from_mode(0o555)).unwrap();
    let r = get(&format!("{}/a.jpg", s.base), CHROME).await;
    std::fs::set_permissions(&s.root, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(r.status, 500);
    assert!(logged(&s, "fs.error"), "{:?}", s.lines.lock().unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn proxy_probe() {
    let (o, addr) = origin().await;
    o.put("/", b"top".to_vec(), Some("t"), None);
    let s = proxy(addr, "").await;
    let p = s.app.proxy.as_ref().unwrap();
    assert_eq!(p.probe(Duration::from_secs(2)).await, Ok(StatusCode::OK));
    o.delay_ms.store(1500, Ordering::SeqCst);
    assert!(p
        .probe(Duration::from_millis(200))
        .await
        .unwrap_err()
        .contains("no answer"));
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap();
    let down = proxy(closed, "").await;
    assert!(down
        .app
        .proxy
        .as_ref()
        .unwrap()
        .probe(Duration::from_secs(2))
        .await
        .is_err());
}

/// `/server-status/x.png` ends like an image, but the origin answers with a page (PATH_INFO): never relayed or stored.
#[tokio::test]
async fn proxy_relays_nothing_but_images() {
    for (reply, why) in [
        (
            &b"HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: 6\r\nconnection: close\r\n\r\nsecret"[..],
            "declared",
        ),
        (
            &b"HTTP/1.1 200 OK\r\ncontent-type: application/octet-stream\r\ncontent-length: 6\r\nconnection: close\r\n\r\nsecret"[..],
            "sniffed",
        ),
        (
            &b"HTTP/1.1 200 OK\r\ncontent-length: 6\r\nconnection: close\r\n\r\nsecret"[..],
            "no type",
        ),
    ] {
        let s = proxy(raw_origin(reply, false).await, "").await;
        let r = get(&format!("{}/server-status/x.png", s.base), CHROME).await;
        assert_eq!(r.status, StatusCode::BAD_GATEWAY, "{why}");
        assert!(!r.body.windows(6).any(|w| w == b"secret"), "{why}");
        assert!(!s.root.join("server-status/x.png").exists(), "{why}");
    }
    // Passed through (excluded): the declared type decides.
    let html = b"HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: 6\r\nconnection: close\r\n\r\nsecret";
    let s = proxy(raw_origin(html, false).await, "exclude = [\"x/**\"]\n").await;
    let r = get(&format!("{}/x/a.png", s.base), CHROME).await;
    assert_eq!(r.status, StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn proxy_makes_no_directory_where_a_copy_belongs() {
    let (o, addr) = origin().await;
    o.put("/a.jpg", jpg(), Some("\"1\""), None);
    o.put("/a.jpg/x.jpg", jpg(), Some("\"1\""), None);
    o.put("/a.jpg.json/x.jpg", jpg(), Some("\"1\""), None);
    let s = proxy(addr, "").await;
    for p in ["/a.jpg/x.jpg", "/a.jpg.json/x.jpg"] {
        let r = get(&format!("{}{p}", s.base), CHROME).await;
        assert_eq!((r.status.as_u16(), r.body == jpg()), (200, true), "{p}: passed through");
    }
    assert!(!s.root.join("a.jpg").exists() && !s.root.join("a.jpg.json").exists());
    assert_eq!(get(&format!("{}/a.jpg", s.base), CHROME).await.status, 200);
    assert!(s.root.join("a.jpg").is_file());
}

/// On a file system that ignores case, another spelling must neither replace nor get the copy; elsewhere the two are
/// simply two copies.
#[tokio::test]
async fn proxy_tells_spellings_apart() {
    let (o, addr) = origin().await;
    let mut other = jpg();
    other.extend_from_slice(b"other");
    o.put("/up/logo.jpg", jpg(), Some("\"1\""), None);
    o.put("/up/LOGO.jpg", other.clone(), Some("\"2\""), None);
    let s = proxy(addr, "").await;
    let clock = Clock::install(&s);
    let of = |p: &str| format!("{}/up/{p}", s.base);
    assert_eq!(get(&of("logo.jpg"), "image/jpeg").await.body, jpg());
    clock.advance(7200);
    assert_eq!(get(&of("LOGO.jpg"), "image/jpeg").await.body, other);
    assert_eq!(get(&of("logo.jpg"), "image/jpeg").await.body, jpg());
}

#[tokio::test]
async fn proxy_stores_a_copy_for_a_query_that_starts_with_a_dot() {
    let (o, addr) = origin().await;
    o.put("/a.jpg?.x", jpg(), Some("\"1\""), None);
    let s = proxy(addr, "").await;
    for _ in 0..2 {
        assert_eq!(get(&format!("{}/a.jpg?.x", s.base), CHROME).await.status, 200);
    }
    assert_eq!(o.hits(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn a_fifo_is_not_opened() {
    let dir = site();
    let p = std::ffi::CString::new(dir.path().join("html/pipe").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(p.as_ptr(), 0o644) }, 0);
    let s = start(dir, LOCAL).await;
    let r = tokio::time::timeout(Duration::from_secs(10), get(&format!("{}/pipe", s.base), CHROME)).await;
    assert_eq!(r.expect("answered at once").status, 404);
}
