//! The response body: nothing, bytes, a file range, or an origin's body passed
//! through. A hook runs when the body is dropped, that is once hyper has sent
//! the response (or the client went away): that is when "convert after the
//! response" starts.

use std::pin::Pin;
use std::task::{Context, Poll};

use bytes::Bytes;
use http_body::{Body, Frame, SizeHint};
use tokio::io::{AsyncRead, ReadBuf};

pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Runs once when the response body is dropped.
pub type AfterResponse = Box<dyn FnOnce() + Send>;

const CHUNK: usize = 64 * 1024;

enum Inner {
    Empty,
    Full(Option<Bytes>),
    File {
        file: tokio::fs::File,
        remaining: u64,
        buf: Box<[u8]>,
    },
    Incoming(hyper::body::Incoming),
}

pub struct RespBody {
    inner: Inner,
    after: Option<AfterResponse>,
}

impl RespBody {
    pub fn empty() -> RespBody {
        RespBody {
            inner: Inner::Empty,
            after: None,
        }
    }

    pub fn bytes(b: impl Into<Bytes>) -> RespBody {
        RespBody {
            inner: Inner::Full(Some(b.into())),
            after: None,
        }
    }

    /// `len` bytes from the file's current position.
    pub fn file(file: std::fs::File, len: u64) -> RespBody {
        RespBody {
            inner: Inner::File {
                file: tokio::fs::File::from_std(file),
                remaining: len,
                buf: vec![0u8; CHUNK].into_boxed_slice(),
            },
            after: None,
        }
    }

    pub fn incoming(b: hyper::body::Incoming) -> RespBody {
        RespBody {
            inner: Inner::Incoming(b),
            after: None,
        }
    }

    pub fn after(mut self, hook: Option<AfterResponse>) -> RespBody {
        self.after = hook;
        self
    }
}

impl Drop for RespBody {
    fn drop(&mut self) {
        if let Some(f) = self.after.take() {
            f();
        }
    }
}

impl Body for RespBody {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, BoxError>>> {
        let this = self.get_mut();
        match &mut this.inner {
            Inner::Empty => Poll::Ready(None),
            Inner::Full(b) => Poll::Ready(b.take().map(|b| Ok(Frame::data(b)))),
            Inner::File { file, remaining, buf } => {
                if *remaining == 0 {
                    return Poll::Ready(None);
                }
                let n = (*remaining).min(buf.len() as u64) as usize;
                let mut rb = ReadBuf::new(&mut buf[..n]);
                match Pin::new(file).poll_read(cx, &mut rb) {
                    Poll::Pending => Poll::Pending,
                    Poll::Ready(Err(e)) => Poll::Ready(Some(Err(e.into()))),
                    Poll::Ready(Ok(())) => {
                        let got = rb.filled();
                        if got.is_empty() {
                            // The file shrank after it was opened.
                            *remaining = 0;
                            return Poll::Ready(Some(Err("file truncated while sending".into())));
                        }
                        *remaining -= got.len() as u64;
                        Poll::Ready(Some(Ok(Frame::data(Bytes::copy_from_slice(got)))))
                    }
                }
            }
            Inner::Incoming(b) => Pin::new(b).poll_frame(cx).map_err(Into::into),
        }
    }

    fn is_end_stream(&self) -> bool {
        match &self.inner {
            Inner::Empty => true,
            Inner::Full(b) => b.is_none(),
            Inner::File { remaining, .. } => *remaining == 0,
            Inner::Incoming(b) => b.is_end_stream(),
        }
    }

    fn size_hint(&self) -> SizeHint {
        match &self.inner {
            Inner::Empty => SizeHint::with_exact(0),
            Inner::Full(b) => SizeHint::with_exact(b.as_ref().map_or(0, |b| b.len() as u64)),
            Inner::File { remaining, .. } => SizeHint::with_exact(*remaining),
            Inner::Incoming(b) => b.size_hint(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body_util::BodyExt;
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    #[tokio::test]
    async fn bodies_and_their_hook() {
        let ran = Arc::new(AtomicBool::new(false));
        let r2 = ran.clone();
        let b = RespBody::empty().after(Some(Box::new(move || r2.store(true, Ordering::SeqCst))));
        assert!(b.is_end_stream());
        assert_eq!(b.size_hint().exact(), Some(0));
        assert!(b.collect().await.unwrap().to_bytes().is_empty());
        assert!(ran.load(Ordering::SeqCst), "the hook runs once the body is gone");

        let b = RespBody::bytes("abc");
        assert_eq!(b.size_hint().exact(), Some(3));
        assert!(!b.is_end_stream());
        assert_eq!(&b.collect().await.unwrap().to_bytes()[..], b"abc");

        let mut f = tempfile::tempfile().unwrap();
        let data: Vec<u8> = (0..200_000u32).map(|i| i as u8).collect();
        f.write_all(&data).unwrap();
        use std::io::{Seek, SeekFrom};
        f.seek(SeekFrom::Start(10)).unwrap();
        let b = RespBody::file(f, 150_000);
        assert_eq!(b.size_hint().exact(), Some(150_000));
        let got = b.collect().await.unwrap().to_bytes();
        assert_eq!(&got[..], &data[10..150_010], "several chunks from the position");
    }

    #[tokio::test]
    async fn a_file_that_shrank_ends_with_an_error() {
        let mut f = tempfile::tempfile().unwrap();
        f.write_all(b"short").unwrap();
        use std::io::{Seek, SeekFrom};
        f.seek(SeekFrom::Start(0)).unwrap();
        let b = RespBody::file(f, 100);
        let Err(err) = b.collect().await else {
            panic!("an error, not a short body")
        };
        assert!(err.to_string().contains("truncated"), "{err}");
    }
}
