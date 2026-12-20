//! Listening (TCP or a UNIX socket), routing a request, and the graceful stop.

use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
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
        tokio::pin!(stop);
        loop {
            // At most MAX_CONNECTIONS at once: further clients wait in the listen backlog.
            let permit = tokio::select! {
                _ = &mut stop => break,
                p = slots.clone().acquire_owned() => p.expect("never closed"),
            };
            let io = tokio::select! {
                _ = &mut stop => break,
                accepted = accept(&self.listener) => match accepted {
                    Ok(io) => io,
                    Err(e) => {
                        app.log.emit(Event::error(events::FS_ERROR).err(format!("accept: {e}")));
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    }
                },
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

/// A client that reads nothing for this long while a response waits to be written is dropped
/// (a slow reader would otherwise hold its connection and file descriptors forever).
const WRITE_STALL: Duration = Duration::from_secs(60);

type Io = TokioIo<Box<dyn Stream>>;

/// Fails writes that make no progress for `limit`. Reads are not limited here (hyper's
/// `header_read_timeout` bounds the request head; a response being computed is not a stall).
pub(crate) struct StallGuard<S> {
    inner: S,
    limit: Duration,
    stalled: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl<S> StallGuard<S> {
    pub(crate) fn new(inner: S, limit: Duration) -> Self {
        StallGuard {
            inner,
            limit,
            stalled: None,
        }
    }

    fn check<T>(&mut self, cx: &mut Context<'_>, r: Poll<std::io::Result<T>>) -> Poll<std::io::Result<T>> {
        match r {
            Poll::Pending => {
                let limit = self.limit;
                let sleep = self.stalled.get_or_insert_with(|| Box::pin(tokio::time::sleep(limit)));
                if sleep.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "the client read nothing",
                    )));
                }
                Poll::Pending
            }
            ready => {
                self.stalled = None;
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

async fn accept(l: &Listener) -> std::io::Result<Io> {
    match l {
        Listener::Tcp(l) => {
            let (s, _) = l.accept().await?;
            let _ = s.set_nodelay(true);
            Ok(TokioIo::new(
                Box::new(StallGuard::new(s, WRITE_STALL)) as Box<dyn Stream>
            ))
        }
        #[cfg(unix)]
        Listener::Unix(l, _) => {
            let (s, _) = l.accept().await?;
            Ok(TokioIo::new(
                Box::new(StallGuard::new(s, WRITE_STALL)) as Box<dyn Stream>
            ))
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
        let mut w = StallGuard::new(ours, Duration::from_millis(200));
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
}
