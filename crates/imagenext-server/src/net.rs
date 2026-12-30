//! Listening (TCP or a UNIX socket), routing a request, and the graceful stop.

use std::collections::HashMap;
use std::convert::Infallible;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use http::header;
use http::{Method, Request, Response, StatusCode};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use imagenext_core::config::Listen;
use imagenext_core::log::{events, Event};
use imagenext_core::RelPath;

use crate::app::{App, OriginNote};
use crate::body::RespBody;
use crate::files::{self, Conditional};

/// The health check path.
pub const HEALTH: &str = "/_imagenext/health";

/// Routes one request. Every response says `X-Content-Type-Options: nosniff`: a browser never
/// guesses another type than the one sent (an origin's HTML under an image name stays an image).
pub async fn handle(app: &'static App, req: Request<Incoming>) -> Response<RespBody> {
    let mut r = route(app, req).await;
    r.headers_mut()
        .entry(header::HeaderName::from_static("x-content-type-options"))
        .or_insert(http::HeaderValue::from_static("nosniff"));
    r
}

async fn route(app: &'static App, req: Request<Incoming>) -> Response<RespBody> {
    let head = req.method() == Method::HEAD;
    if req.method() != Method::GET && !head {
        let mut r = files::text(StatusCode::METHOD_NOT_ALLOWED, "method not allowed", false);
        r.headers_mut()
            .insert(header::ALLOW, http::HeaderValue::from_static("GET, HEAD"));
        return r;
    }
    if req.uri().path() == HEALTH {
        return tokio::task::spawn_blocking(move || app.health(head))
            .await
            .unwrap_or_else(|_| files::text(StatusCode::INTERNAL_SERVER_ERROR, "internal error", head));
    }
    if app.proxy.is_some() {
        return crate::proxy::handle(app, req).await;
    }
    let cond = Conditional::from_request(req.method(), req.headers());
    let rel = match RelPath::from_url_path(req.uri().path()) {
        Ok(r) => r,
        Err(e) => {
            app.log.emit(
                Event::debug(events::PATH_REJECTED)
                    .field("url", req.uri().path().to_string())
                    .text(format!("{} {e:?}", req.uri().path())),
            );
            return files::text(StatusCode::BAD_REQUEST, "bad request", head);
        }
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
    tokio::task::spawn_blocking(move || {
        app.serve(&rel, accept.as_deref(), &cond, OriginNote::None, request_id.as_deref())
    })
    .await
    .unwrap_or_else(|_| files::text(StatusCode::INTERNAL_SERVER_ERROR, "internal error", head))
}

enum Listener {
    Tcp(tokio::net::TcpListener),
    #[cfg(unix)]
    Unix(tokio::net::UnixListener, std::path::PathBuf),
}

/// Binds `listen`. A UNIX socket replaces a stale socket file and is made
/// `0660` (owner and group: the web server's user runs the daemon).
async fn bind(listen: &Listen) -> std::io::Result<Listener> {
    match listen {
        Listen::Tcp(addr) => Ok(Listener::Tcp(tokio::net::TcpListener::bind(addr.as_str()).await?)),
        #[cfg(unix)]
        Listen::Unix(path) => {
            use std::os::unix::fs::{FileTypeExt, PermissionsExt};
            if let Ok(md) = std::fs::symlink_metadata(path) {
                if md.file_type().is_socket() {
                    std::fs::remove_file(path)?;
                }
            }
            let l = tokio::net::UnixListener::bind(path)?;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))?;
            Ok(Listener::Unix(l, path.clone()))
        }
        #[cfg(not(unix))]
        Listen::Unix(_) => Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "unix sockets are not supported on this system: use host:port",
        )),
    }
}

/// The address actually bound (for tests that listen on port 0).
pub struct Bound {
    listener: Listener,
}

impl Bound {
    pub async fn new(listen: &Listen) -> std::io::Result<Bound> {
        Ok(Bound {
            listener: bind(listen).await?,
        })
    }

    pub fn local_addr(&self) -> Option<std::net::SocketAddr> {
        match &self.listener {
            Listener::Tcp(l) => l.local_addr().ok(),
            #[cfg(unix)]
            Listener::Unix(..) => None,
        }
    }

    /// Serves until `stop` completes, then lets in-flight responses finish
    /// (up to 30 seconds).
    pub async fn serve(self, app: &'static App, stop: impl Future<Output = ()>) {
        let graceful = GracefulShutdown::new();
        let slots = std::sync::Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS));
        let clients = Clients::default();
        tokio::pin!(stop);
        loop {
            // At most MAX_CONNECTIONS at once: further clients wait in the listen backlog.
            let permit = tokio::select! {
                _ = &mut stop => break,
                p = slots.clone().acquire_owned() => p.expect("never closed"),
            };
            let (io, peer) = tokio::select! {
                _ = &mut stop => break,
                accepted = accept(&self.listener) => match accepted {
                    Ok(x) => x,
                    Err(e) => {
                        app.log.emit(Event::error(events::FS_ERROR).err(format!("accept: {e}")));
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    }
                },
            };
            // Closed at once: while the server is half full, no single client may take the rest.
            let busy = MAX_CONNECTIONS - slots.available_permits() > MAX_CONNECTIONS / 2;
            let Some(place) = clients.enter(
                peer.and_then(client_key),
                if busy { MAX_PER_CLIENT } else { usize::MAX },
            ) else {
                continue;
            };
            let conn = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(30))
                .serve_connection(
                    io,
                    service_fn(move |req| async move { Ok::<_, Infallible>(handle(app, req).await) }),
                );
            let conn = graceful.watch(conn);
            tokio::spawn(async move {
                let _ = conn.await;
                drop(place);
                drop(permit);
            });
        }
        #[cfg(unix)]
        if let Listener::Unix(_, path) = &self.listener {
            let _ = std::fs::remove_file(path);
        }
        drop(self.listener);
        let _ = tokio::time::timeout(Duration::from_secs(30), graceful.shutdown()).await;
    }
}

/// Connections served at once (the units set `LimitNOFILE=65536`; each also opens files).
const MAX_CONNECTIONS: usize = 4096;

/// Connections one client may hold while more than half of [`MAX_CONNECTIONS`] are taken.
const MAX_PER_CLIENT: usize = 128;

/// Who a connection counts for: an IPv4 address or an IPv6 /64. `None` (never limited) for loopback and private
/// addresses: a web server or proxy in front, which brings everyone's requests.
fn client_key(ip: IpAddr) -> Option<IpAddr> {
    match ip.to_canonical() {
        IpAddr::V4(a) if a.is_loopback() || a.is_private() || a.is_link_local() => None,
        IpAddr::V4(a) => Some(IpAddr::V4(a)),
        IpAddr::V6(a) if a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local() => None,
        IpAddr::V6(a) => Some(IpAddr::V6((u128::from(a) >> 64 << 64).into())),
    }
}

/// Open connections per client.
#[derive(Default, Clone)]
struct Clients(Arc<Mutex<HashMap<IpAddr, usize>>>);

/// A counted connection; dropping it gives the place back.
struct Place(Clients, Option<IpAddr>);

impl Clients {
    fn enter(&self, key: Option<IpAddr>, limit: usize) -> Option<Place> {
        if let Some(k) = key {
            let mut m = self.0.lock().unwrap();
            if m.get(&k).copied().unwrap_or(0) >= limit {
                return None;
            }
            *m.entry(k).or_default() += 1;
        }
        Some(Place(self.clone(), key))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let Some(k) = self.1 else { return };
        let mut m = self.0 .0.lock().unwrap();
        if let Some(n) = m.get_mut(&k) {
            *n -= 1;
            if *n == 0 {
                m.remove(&k);
            }
        }
    }
}

/// A client that takes less than [`WRITE_MIN`] in this much time spent waiting for it while a response waits to be written is dropped
/// (a slow reader would otherwise hold its connection and file descriptors forever).
const WRITE_STALL: Duration = Duration::from_secs(60);
/// See [`WRITE_STALL`]: about 1 KB/s, far below any usable connection.
const WRITE_MIN: u64 = 64 * 1024;

type Io = TokioIo<Box<dyn Stream>>;

/// Fails writes once `limit` was spent waiting for the client and it took less than `min` bytes meanwhile; then
/// counts again. Time in which nothing waits to be written does not count. Reads are not limited here (hyper's
/// `header_read_timeout` bounds the request head; a response being computed is not a stall).
pub(crate) struct StallGuard<S> {
    inner: S,
    limit: Duration,
    min: u64,
    /// The wait under way: when it began, and when `limit` is used up.
    stalled: Option<(tokio::time::Instant, Pin<Box<tokio::time::Sleep>>)>,
    /// Earlier waits, and the bytes taken since the count began.
    waited: Duration,
    taken: u64,
}

impl<S> StallGuard<S> {
    pub(crate) fn new(inner: S, limit: Duration, min: u64) -> Self {
        StallGuard {
            inner,
            limit,
            min,
            stalled: None,
            waited: Duration::ZERO,
            taken: 0,
        }
    }

    fn check<T>(&mut self, cx: &mut Context<'_>, r: Poll<std::io::Result<T>>) -> Poll<std::io::Result<T>> {
        match r {
            Poll::Pending => {
                let left = self.limit.saturating_sub(self.waited);
                let (_, sleep) = self
                    .stalled
                    .get_or_insert_with(|| (tokio::time::Instant::now(), Box::pin(tokio::time::sleep(left))));
                if sleep.as_mut().poll(cx).is_ready() {
                    if self.taken >= self.min {
                        // Slow, but reading: count again.
                        (self.waited, self.taken, self.stalled) = (Duration::ZERO, 0, None);
                        return self.check(cx, Poll::Pending);
                    }
                    return Poll::Ready(Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "the client reads too slowly",
                    )));
                }
                Poll::Pending
            }
            ready => {
                if let Some((since, _)) = self.stalled.take() {
                    self.waited += since.elapsed();
                }
                ready
            }
        }
    }
}

impl<S: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for StallGuard<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<S: tokio::io::AsyncWrite + Unpin> tokio::io::AsyncWrite for StallGuard<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        let r = Pin::new(&mut self.inner).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = &r {
            self.taken += *n as u64;
        }
        self.check(cx, r)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let r = Pin::new(&mut self.inner).poll_flush(cx);
        self.check(cx, r)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let r = Pin::new(&mut self.inner).poll_shutdown(cx);
        self.check(cx, r)
    }
}

trait Stream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> Stream for T {}

async fn accept(l: &Listener) -> std::io::Result<(Io, Option<IpAddr>)> {
    match l {
        Listener::Tcp(l) => {
            let (s, peer) = l.accept().await?;
            let _ = s.set_nodelay(true);
            let io = Box::new(StallGuard::new(s, WRITE_STALL, WRITE_MIN)) as Box<dyn Stream>;
            Ok((TokioIo::new(io), Some(peer.ip())))
        }
        #[cfg(unix)]
        Listener::Unix(l, _) => {
            let (s, _) = l.accept().await?;
            let io = Box::new(StallGuard::new(s, WRITE_STALL, WRITE_MIN)) as Box<dyn Stream>;
            Ok((TokioIo::new(io), None))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    // Paused clock: tokio advances it whenever every task waits, so the test takes no real time.
    #[tokio::test(start_paused = true)]
    async fn a_client_that_stops_reading_is_dropped_one_that_reads_is_not() {
        // A 64-byte pipe: writes block until the other side reads.
        let (ours, mut theirs) = tokio::io::duplex(64);
        let mut w = StallGuard::new(ours, Duration::from_millis(200), 128);
        let reader = tokio::spawn(async move {
            let mut buf = vec![0u8; 4096];
            let mut got = 0;
            // reads slowly (every 50 ms, well within the limit) for a while, then stops
            while got < 1024 {
                tokio::time::sleep(Duration::from_millis(50)).await;
                got += theirs.read(&mut buf).await.unwrap();
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
            drop(theirs);
        });
        let t0 = tokio::time::Instant::now();
        let mut sent = 0usize;
        let err = loop {
            match w.write(&[7u8; 64]).await {
                Ok(n) => sent += n,
                Err(e) => break e,
            }
        };
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(sent >= 1024, "slow but steady reading is no stall: {sent}");
        assert!(
            t0.elapsed() < Duration::from_secs(3),
            "dropped long before the reader went away"
        );
        reader.abort();
    }

    /// 8 KB now and then never waits a whole minute at once, yet would hold a connection for days.
    #[tokio::test(start_paused = true)]
    async fn a_client_that_trickles_is_dropped() {
        let (ours, mut theirs) = tokio::io::duplex(64);
        let mut w = StallGuard::new(ours, Duration::from_millis(200), 1024);
        let reader = tokio::spawn(async move {
            let mut buf = [0u8; 16];
            loop {
                tokio::time::sleep(Duration::from_millis(150)).await;
                if theirs.read(&mut buf).await.unwrap() == 0 {
                    break;
                }
            }
        });
        let t0 = tokio::time::Instant::now();
        let err = loop {
            if let Err(e) = w.write(&[7u8; 64]).await {
                break e;
            }
        };
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(t0.elapsed() <= Duration::from_millis(400), "{:?}", t0.elapsed());
        reader.abort();
    }

    #[test]
    fn clients_are_counted_by_address_and_the_proxy_in_front_is_not() {
        let key = |s: &str| client_key(s.parse().unwrap());
        for s in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.9",
            "::1",
            "fd00::1",
            "::ffff:127.0.0.1",
        ] {
            assert_eq!(key(s), None, "{s}");
        }
        assert_eq!(key("2001:db8:1:2::a"), key("2001:db8:1:2:ffff::b"), "one /64");
        assert_ne!(key("2001:db8:1:2::a"), key("2001:db8:1:3::a"));
        assert_eq!(key("::ffff:203.0.113.5"), key("203.0.113.5"));

        let c = Clients::default();
        let k = key("203.0.113.5");
        let a = c.enter(k, 2).unwrap();
        let _b = c.enter(k, 2).unwrap();
        assert!(c.enter(k, 2).is_none(), "full");
        assert!(c.enter(key("203.0.113.6"), 2).is_some(), "others are not");
        assert!((0..9).all(|_| c.enter(None, 0).is_some()));
        drop(a);
        assert!(c.enter(k, 2).is_some());
    }
}
