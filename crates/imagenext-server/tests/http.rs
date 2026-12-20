//! The daemon over real HTTP: local mode against a document root, proxy mode
//! against an origin served by the test. Conversions are awaited through the
//! pool (no sleeps); proxy freshness uses an injected clock.

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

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

const CHROME: &str = "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8";
const LEGACY: &str = "image/png,image/*;q=0.8,*/*;q=0.5";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../imagenext-codec/testdata")
}

struct Server {
    app: &'static App,
    base: String,
    root: PathBuf,
    cache: PathBuf,
    _dir: tempfile::TempDir,
    lines: Arc<Mutex<Vec<String>>>,
}

async fn start(dir: tempfile::TempDir, toml: &str) -> Server {
    // The default cache_dir and state_dir are under /var/lib/imagenext/<site> on Linux, which a test cannot
    // write (written before `toml`, which may end in a group table).
    let mut dirs = String::new();
    for key in ["cache_dir", "state_dir"] {
        if !toml.contains(key) {
            let sub = key.trim_end_matches("_dir");
            dirs.push_str(&format!("{key} = \"{}\"\n", dir.path().join(sub).display()));
        }
    }
    let text = format!(
        "listen = \"127.0.0.1:0\"\nmin_free = \"0\"\nrecords_map_size_mb = 16\ndebug_header = true\n{dirs}{toml}"
    );
    let cfg = Config::parse(Form::Server, &text, dir.path(), &Platform::current()).unwrap();
    let (root, cache) = (cfg.root.clone(), cfg.cache_dir.clone());
    let (log, lines) = Logger::memory("server", LogLevel::Debug, LogFormat::Text);
    let app = App::start(cfg, log).unwrap();
    let bound = Bound::new(&Listen::Tcp("127.0.0.1:0".into())).await.unwrap();
    let addr = bound.local_addr().unwrap();
    tokio::spawn(bound.serve(app, std::future::pending()));
    Server {
        app,
        base: format!("http://{addr}"),
        root,
        cache,
        _dir: dir,
        lines,
    }
}

/// A document root with a JPEG, a PNG, a GIF and a page.
fn site() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("html");
    std::fs::create_dir_all(root.join("img")).unwrap();
    std::fs::copy(fixtures().join("photo-like.jpg"), root.join("img/photo.jpg")).unwrap();
    std::fs::copy(fixtures().join("photo-like.png"), root.join("img/photo.png")).unwrap();
    std::fs::copy(fixtures().join("animated-3frames.gif"), root.join("img/anim.gif")).unwrap();
    std::fs::write(root.join("index.html"), "<html></html>").unwrap();
    std::fs::write(root.join(".htaccess"), "secret").unwrap();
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
        body: body.collect().await.unwrap().to_bytes(),
    }
}

async fn get(url: &str, accept: &str) -> Got {
    request("GET", url, &[("accept", accept)]).await
}

/// Waits until `n` conversions were handled since the start.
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

#[tokio::test(flavor = "multi_thread")]
async fn original_first_then_the_variant() {
    let s = start(site(), "root = \"html\"\n").await;
    let url = format!("{}/img/photo.jpg", s.base);
    let first = get(&url, CHROME).await;
    assert_eq!(first.status, 200);
    assert_eq!(first.h("content-type"), "image/jpeg");
    assert_eq!(first.h("vary"), "Accept");
    assert_eq!(first.h("x-imagenext"), "original; reason=not-converted-yet; converting");
    assert_eq!(first.h("cache-control"), "", "no Cache-Control by default");
    assert_eq!(first.h("x-content-type-options"), "nosniff");
    assert_eq!(
        first.body.len() as u64,
        std::fs::metadata(s.root.join("img/photo.jpg")).unwrap().len()
    );
    converted(&s, 1).await;
    let second = get(&url, CHROME).await;
    assert_eq!(second.status, 200);
    assert_eq!(second.h("content-type"), "image/webp");
    assert_eq!(second.h("vary"), "Accept");
    assert_eq!(second.h("x-imagenext"), "variant=webp");
    assert_eq!(second.h("x-content-type-options"), "nosniff");
    assert!(second.body.len() < first.body.len());
    assert_ne!(second.h("etag"), first.h("etag"));
    assert!(s.cache.join("img/photo.jpg.webp").is_file());
    // A browser without WebP keeps the original, with Vary.
    let legacy = get(&url, LEGACY).await;
    assert_eq!(legacy.h("content-type"), "image/jpeg");
    assert_eq!(legacy.h("vary"), "Accept");
    assert_eq!(legacy.h("x-imagenext"), "original; reason=not-accepted");
    // The query is ignored in local mode.
    assert_eq!(get(&format!("{url}?v=3"), CHROME).await.h("content-type"), "image/webp");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replaced_original_is_never_served_its_old_variant() {
    let s = start(site(), "root = \"html\"\n").await;
    let url = format!("{}/img/photo.jpg", s.base);
    get(&url, CHROME).await;
    converted(&s, 1).await;
    let old = get(&url, CHROME).await;
    assert_eq!(old.h("content-type"), "image/webp");
    // Replace the original (another image, a later time).
    let path = s.root.join("img/photo.jpg");
    std::fs::copy(fixtures().join("landscape-like.jpg"), &path).unwrap();
    let f = std::fs::File::options().write(true).open(&path).unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(5)).unwrap();
    drop(f);
    let after = get(&url, CHROME).await;
    assert_eq!(
        after.h("content-type"),
        "image/jpeg",
        "the new original, not the old variant"
    );
    assert_eq!(after.body.len() as u64, std::fs::metadata(&path).unwrap().len());
    converted(&s, 2).await;
    let new = get(&url, CHROME).await;
    assert_eq!(new.h("content-type"), "image/webp");
    assert_ne!(new.body, old.body);
}

/// `imagenext-batch reset` by another process removes `settings` and
/// `records/`: the server reopens them instead of reading the deleted records.
#[tokio::test(flavor = "multi_thread")]
async fn a_reset_by_another_process_is_picked_up() {
    let s = start(site(), "root = \"html\"\n").await;
    let url = format!("{}/img/photo.jpg", s.base);
    get(&url, CHROME).await;
    converted(&s, 1).await;
    assert_eq!(get(&url, CHROME).await.h("content-type"), "image/webp");
    let cfg = s.app.cfg.clone();
    // As `imagenext-batch reset` would (the worker lock is not held by the server).
    imagenext_worker::reset(&cfg, &Logger::null()).unwrap();
    assert!(!s.cache.join("img/photo.jpg.webp").exists());
    let app = s.app;
    tokio::task::spawn_blocking(move || app.refresh()).await.unwrap();
    let again = get(&url, CHROME).await;
    assert_eq!(again.h("x-imagenext"), "original; reason=not-converted-yet; converting");
    converted(&s, 2).await;
    assert_eq!(get(&url, CHROME).await.h("content-type"), "image/webp");
    assert!(cfg.state_dir.join("records/data.mdb").is_file());
    assert!(s.lines.lock().unwrap().iter().any(|l| l.contains("store.reopen")));
}

#[tokio::test(flavor = "multi_thread")]
async fn cache_headers_when_set() {
    let s = start(site(), "root = \"html\"\nshort_cache = \"5s\"\nlong_cache = \"1d\"\n").await;
    let url = format!("{}/img/photo.jpg", s.base);
    assert_eq!(get(&url, CHROME).await.h("cache-control"), "public, max-age=5");
    converted(&s, 1).await;
    assert_eq!(get(&url, CHROME).await.h("cache-control"), "public, max-age=86400");
    assert_eq!(get(&url, LEGACY).await.h("cache-control"), "public, max-age=86400");
}

#[tokio::test(flavor = "multi_thread")]
async fn conditional_range_and_head() {
    let s = start(site(), "root = \"html\"\n").await;
    let url = format!("{}/img/photo.jpg", s.base);
    let full = get(&url, LEGACY).await;
    let etag = full.h("etag").to_string();
    let lm = full.h("last-modified").to_string();
    let len = full.body.len();
    let nm = request("GET", &url, &[("accept", LEGACY), ("if-none-match", &etag)]).await;
    assert_eq!(nm.status, 304);
    assert!(nm.body.is_empty());
    assert_eq!(nm.h("etag"), etag);
    assert_eq!(nm.h("vary"), "Accept");
    let ims = request("GET", &url, &[("accept", LEGACY), ("if-modified-since", &lm)]).await;
    assert_eq!(ims.status, 304);
    let part = request("GET", &url, &[("accept", LEGACY), ("range", "bytes=10-19")]).await;
    assert_eq!(part.status, 206);
    assert_eq!(part.h("content-range"), format!("bytes 10-19/{len}"));
    assert_eq!(&part.body[..], &full.body[10..20]);
    let tail = request("GET", &url, &[("accept", LEGACY), ("range", "bytes=-5")]).await;
    assert_eq!(&tail.body[..], &full.body[len - 5..]);
    let bad = request("GET", &url, &[("accept", LEGACY), ("range", &format!("bytes={len}-"))]).await;
    assert_eq!(bad.status, 416);
    let stale_if_range = request(
        "GET",
        &url,
        &[("accept", LEGACY), ("range", "bytes=0-1"), ("if-range", "\"other\"")],
    )
    .await;
    assert_eq!(stale_if_range.status, 200);
    let head = request("HEAD", &url, &[("accept", LEGACY)]).await;
    assert_eq!(head.status, 200);
    assert!(head.body.is_empty());
    assert_eq!(head.h("content-length"), len.to_string());
}

#[tokio::test(flavor = "multi_thread")]
async fn errors_pass_and_health() {
    let s = start(site(), "root = \"html\"\n").await;
    assert_eq!(get(&format!("{}/img/missing.jpg", s.base), CHROME).await.status, 404);
    for bad in ["/img/%2e%2e/x.jpg", "/a%2Fb.jpg", "/a%00.jpg", "/c:x.jpg"] {
        assert_eq!(get(&format!("{}{bad}", s.base), CHROME).await.status, 400, "{bad}");
    }
    let post = request("POST", &format!("{}/img/photo.jpg", s.base), &[]).await;
    assert_eq!(post.status, 405);
    assert_eq!(post.h("allow"), "GET, HEAD");
    let page = get(&format!("{}/index.html", s.base), "*/*").await;
    assert_eq!(page.status, 200);
    assert_eq!(page.h("content-type"), "text/html; charset=utf-8");
    assert_eq!(page.h("vary"), "");
    assert_eq!(get(&format!("{}/.htaccess", s.base), "*/*").await.status, 404);
    assert_eq!(get(&format!("{}/img", s.base), "*/*").await.status, 404);
    let health = get(&format!("{}/_imagenext/health", s.base), "*/*").await;
    assert_eq!(health.status, 200);
    assert_eq!(&health.body[..], b"ok\n");
    let lines = s.lines.lock().unwrap().join("\n");
    assert!(lines.contains("path.rejected"), "{lines}");
}

#[tokio::test(flavor = "multi_thread")]
async fn smallest_and_unsupported_formats() {
    let s = start(
        site(),
        "root = \"html\"\npolicy = \"avif\"\n[avif]\npreset = \"fast\"\n",
    )
    .await;
    let url = format!("{}/img/photo.jpg", s.base);
    get(&url, CHROME).await;
    converted(&s, 1).await;
    let v = get(&url, CHROME).await;
    assert_eq!(v.h("content-type"), "image/avif");
    assert_eq!(get(&url, "image/webp,*/*").await.h("content-type"), "image/jpeg");
    // A GIF never becomes AVIF: once known, it will not vary.
    let gif = format!("{}/img/anim.gif", s.base);
    get(&gif, CHROME).await;
    converted(&s, 2).await;
    let g = get(&gif, CHROME).await;
    assert_eq!(g.h("content-type"), "image/gif");
    assert_eq!(g.h("vary"), "");
    assert_eq!(g.h("x-imagenext"), "original; reason=rejected");
}

#[tokio::test(flavor = "multi_thread")]
async fn smallest_makes_a_missing_format_while_serving_the_other() {
    let s = start(
        site(),
        "root = \"html\"\npolicy = \"smallest\"\nrecords = \"off\"\nshort_cache = \"5s\"\nlong_cache = \"1d\"\n[avif]\npreset = \"fast\"\n",
    )
    .await;
    let url = format!("{}/img/photo.jpg", s.base);
    get(&url, CHROME).await;
    converted(&s, 1).await;
    // The WebP is always kept; the AVIF only when it is smaller (else a mark).
    let webp = s.cache.join("img/photo.jpg.webp");
    let avif = s.cache.join("img/photo.jpg.avif");
    let mark = s.cache.join("img/photo.jpg.avif.none");
    assert!(webp.is_file());
    assert!(avif.is_file() != mark.is_file());
    let w = get(&url, "image/webp,*/*").await;
    assert_eq!(w.h("content-type"), "image/webp");
    assert_eq!(w.h("cache-control"), "public, max-age=86400");
    // The AVIF side is gone (removed by hand): the WebP is served, with the short
    // cache, and the AVIF is decided again after the response.
    let _ = std::fs::remove_file(&avif);
    let _ = std::fs::remove_file(&mark);
    let v = get(&url, CHROME).await;
    assert_eq!(v.h("content-type"), "image/webp");
    assert_eq!(v.h("x-imagenext"), "variant=webp; converting");
    assert_eq!(v.h("cache-control"), "public, max-age=5");
    converted(&s, 2).await;
    assert!(avif.is_file() != mark.is_file());
    assert!(!get(&url, CHROME).await.h("x-imagenext").contains("converting"));
}

// ---------------------------------------------------------------- proxy mode

#[derive(Default)]
struct OriginState {
    /// 0: serve files; otherwise answer this status.
    status: AtomicU16,
    /// Seconds to wait before answering.
    delay: AtomicU64,
    hits: AtomicUsize,
    seen: Mutex<Vec<HashMap<String, String>>>,
    files: Mutex<HashMap<String, (Bytes, String)>>,
}

impl OriginState {
    fn put(&self, path: &str, body: Vec<u8>, etag: &str) {
        self.files
            .lock()
            .unwrap()
            .insert(path.to_string(), (Bytes::from(body), format!("\"{etag}\"")));
    }
    fn last(&self) -> HashMap<String, String> {
        self.seen.lock().unwrap().last().cloned().unwrap_or_default()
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
    st.seen.lock().unwrap().push(seen);
    let delay = st.delay.load(Ordering::SeqCst);
    if delay > 0 {
        tokio::time::sleep(Duration::from_secs(delay)).await;
    }
    let status = st.status.load(Ordering::SeqCst);
    if status != 0 {
        return Response::builder()
            .status(status)
            .header("content-type", "text/plain")
            .body(Full::new(Bytes::from("origin says no")))
            .unwrap();
    }
    let key = req.uri().path_and_query().unwrap().to_string();
    let Some((body, etag)) = st.files.lock().unwrap().get(&key).cloned() else {
        return Response::builder().status(404).body(Full::new(Bytes::new())).unwrap();
    };
    if req.headers().get("if-none-match").is_some_and(|v| v == etag.as_str()) {
        return Response::builder()
            .status(304)
            .header("etag", etag)
            .body(Full::new(Bytes::new()))
            .unwrap();
    }
    Response::builder()
        .header("etag", etag)
        .header("content-type", "application/octet-stream")
        .body(Full::new(body))
        .unwrap()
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

async fn proxy(origin: SocketAddr, extra: &str) -> Server {
    let dir = tempfile::tempdir().unwrap();
    start(
        dir,
        &format!(
            "origin = \"http://{origin}\"\norigin_host = \"img.example.com\"\nroot = \"originals\"\ncache_dir = \"cache\"\nstate_dir = \"state\"\nrevalidate = \"1h\"\nerror_cache = \"10s\"\norigin_timeout = \"1s\"\n{extra}"
        ),
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn proxy_fetches_converts_and_revalidates() {
    let (o, addr) = origin().await;
    o.put(
        "/img/a.jpg",
        std::fs::read(fixtures().join("photo-like.jpg")).unwrap(),
        "v1",
    );
    let s = proxy(addr, "").await;
    let clock = Clock::install(&s);
    let url = format!("{}/img/a.jpg", s.base);

    let first = request(
        "GET",
        &url,
        &[("accept", CHROME), ("cookie", "s=1"), ("authorization", "Basic eA==")],
    )
    .await;
    assert_eq!(first.status, 200);
    assert_eq!(first.h("content-type"), "image/jpeg");
    assert_eq!(
        first.h("x-imagenext"),
        "original; reason=not-converted-yet; converting; origin=fetched"
    );
    let seen = o.last();
    assert_eq!(seen.get("host").map(String::as_str), Some("img.example.com"));
    assert!(
        !seen.contains_key("cookie") && !seen.contains_key("authorization"),
        "{seen:?}"
    );
    assert!(s.root.join("img/a.jpg").is_file(), "the copy is kept under root");
    converted(&s, 1).await;

    // Fresh: the origin is not asked.
    let v = get(&url, CHROME).await;
    assert_eq!(v.h("content-type"), "image/webp");
    assert_eq!(v.h("x-imagenext"), "variant=webp; origin=fresh");
    assert_eq!(o.hits.load(Ordering::SeqCst), 1);

    // Stale: revalidated before responding; 304 keeps the variant.
    clock.advance(3601);
    let r = get(&url, CHROME).await;
    assert_eq!(r.h("x-imagenext"), "variant=webp; origin=revalidated");
    assert_eq!(o.last().get("if-none-match").map(String::as_str), Some("\"v1\""));
    assert_eq!(o.hits.load(Ordering::SeqCst), 2);
    assert_eq!(get(&url, CHROME).await.h("x-imagenext"), "variant=webp; origin=fresh");

    // Changed at the origin: the new original now, its variant after.
    o.put(
        "/img/a.jpg",
        std::fs::read(fixtures().join("landscape-like.jpg")).unwrap(),
        "v2",
    );
    clock.advance(3601);
    let changed = get(&url, CHROME).await;
    assert_eq!(changed.h("content-type"), "image/jpeg");
    assert_eq!(
        changed.h("x-imagenext"),
        "original; reason=not-converted-yet; converting; origin=fetched"
    );
    assert_eq!(
        changed.body.len() as u64,
        std::fs::metadata(fixtures().join("landscape-like.jpg")).unwrap().len()
    );
    converted(&s, 2).await;
    assert_eq!(get(&url, CHROME).await.h("content-type"), "image/webp");

    // Removed at the origin: 404, the copy and its variant are gone; remembered.
    o.files.lock().unwrap().clear();
    clock.advance(3601);
    assert_eq!(get(&url, CHROME).await.status, 404);
    assert!(!s.root.join("img/a.jpg").exists());
    assert!(!s.cache.join("img/a.jpg.webp").exists());
    let hits = o.hits.load(Ordering::SeqCst);
    assert_eq!(get(&url, CHROME).await.status, 404);
    assert_eq!(o.hits.load(Ordering::SeqCst), hits, "within error_cache");
    clock.advance(11);
    assert_eq!(get(&url, CHROME).await.status, 404);
    assert_eq!(o.hits.load(Ordering::SeqCst), hits + 1, "after error_cache");
}

#[tokio::test(flavor = "multi_thread")]
async fn proxy_origin_errors() {
    let (o, addr) = origin().await;
    o.put(
        "/img/a.png",
        std::fs::read(fixtures().join("photo-like.png")).unwrap(),
        "p1",
    );
    let s = proxy(addr, "").await;
    let clock = Clock::install(&s);
    let url = format!("{}/img/a.png", s.base);
    assert_eq!(get(&url, LEGACY).await.status, 200);
    converted(&s, 1).await;

    // With a copy, an origin error serves the copy and its variant.
    o.status.store(500, Ordering::SeqCst);
    clock.advance(3601);
    let e = get(&url, CHROME).await;
    assert_eq!(e.status, 200);
    assert_eq!(e.h("x-imagenext"), "variant=webp; origin=error");
    // Without a copy, the origin's answer passes through, remembered.
    let other = format!("{}/img/none.png", s.base);
    let pass = get(&other, CHROME).await;
    assert_eq!(pass.status, 500);
    assert_eq!(&pass.body[..], b"origin says no");
    let hits = o.hits.load(Ordering::SeqCst);
    assert_eq!(get(&other, CHROME).await.status, 500);
    assert_eq!(o.hits.load(Ordering::SeqCst), hits);

    // 403 (and 401, 410): the origin refuses it now. The copy and its variant are removed and the origin's answer
    // is sent, never the copy.
    o.status.store(403, Ordering::SeqCst);
    clock.advance(11); // past error_cache of the 500 above
    clock.advance(3601);
    let refused = get(&url, CHROME).await;
    assert_eq!(refused.status, 403);
    assert_eq!(&refused.body[..], b"origin says no");
    assert!(!s.root.join("img/a.png").exists());
    assert!(!s.cache.join("img/a.png.webp").exists());
    assert_eq!(get(&url, CHROME).await.status, 403, "remembered, no copy");
    o.status.store(0, Ordering::SeqCst);
    clock.advance(11);
    assert_eq!(
        get(&url, LEGACY).await.status,
        200,
        "fetched again once the origin allows it"
    );

    // Timeout: 504.
    o.status.store(0, Ordering::SeqCst);
    o.delay.store(3, Ordering::SeqCst);
    let slow = format!("{}/img/slow.png", s.base);
    assert_eq!(get(&slow, CHROME).await.status, 504);
    o.delay.store(0, Ordering::SeqCst);

    // Unreachable: 502.
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap();
    let down = proxy(closed, "").await;
    assert_eq!(get(&format!("{}/img/a.png", down.base), CHROME).await.status, 502);
}

#[tokio::test(flavor = "multi_thread")]
async fn proxy_queries_and_pass_through() {
    let (o, addr) = origin().await;
    let jpg = std::fs::read(fixtures().join("photo-like.jpg")).unwrap();
    o.put("/img/a.jpg?w=300", jpg.clone(), "q1");
    o.put(
        "/img/a.jpg?w=600",
        std::fs::read(fixtures().join("landscape-like.jpg")).unwrap(),
        "q2",
    );
    o.put("/index.html", b"<html>hi</html>".to_vec(), "h1");
    let s = proxy(addr, "").await;
    let a = get(&format!("{}/img/a.jpg?w=300", s.base), CHROME).await;
    let b = get(&format!("{}/img/a.jpg?w=600", s.base), CHROME).await;
    assert_eq!(a.status, 200);
    assert_eq!(b.status, 200);
    assert_ne!(a.body, b.body);
    let stored: Vec<_> = std::fs::read_dir(s.root.join("img/a.jpg{q}")).unwrap().collect();
    assert_eq!(stored.len(), 2);
    converted(&s, 2).await;
    assert_eq!(
        get(&format!("{}/img/a.jpg?w=300", s.base), CHROME)
            .await
            .h("content-type"),
        "image/webp"
    );
    assert_eq!(o.last().get(":path").map(String::as_str), Some("/img/a.jpg?w=600"));
    // Not an image: 404, and the origin is not asked (D-19: the proxy is no way into the origin).
    let before = o.last().get(":path").cloned();
    let page = get(&format!("{}/index.html", s.base), "*/*").await;
    assert_eq!(page.status, 404);
    assert!(!s.root.join("index.html").exists());
    o.put("/", b"<html>top</html>".to_vec(), "t1");
    assert_eq!(get(&format!("{}/", s.base), "*/*").await.status, 404);
    assert_eq!(get(&format!("{}/server-status?auto", s.base), "*/*").await.status, 404);
    assert_eq!(
        o.last().get(":path").cloned(),
        before,
        "nothing but images reaches the origin"
    );
    assert_eq!(get(&format!("{}/img/missing.jpg", s.base), CHROME).await.status, 404);
    // An image path that cannot be a file name is still refused.
    assert_eq!(get(&format!("{}/img/%2e%2e/x.jpg", s.base), CHROME).await.status, 400);
}
