//! Streaming bodies. Neither direction is buffered; each wrapper enforces one limit.

use std::error::Error;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use hyper::body::{Body, Bytes, Frame, Incoming, SizeHint};
use tokio::time::{Sleep, sleep};

use crate::log;

pub type BoxError = Box<dyn Error + Send + Sync>;
type PolledFrame = Poll<Option<Result<Frame<Bytes>, BoxError>>>;

/// Where an upload stands, so that a failed forward can be blamed on the right side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadStatus {
    /// Nothing is owed by the client: the upstream has to read or answer.
    WaitingForUpstream,
    WaitingForClient,
    TooLarge,
    /// The client disconnected or sent a malformed body.
    ClientFailed,
}

/// One client upload. It outlives the attempts to forward it, because a request that never left
/// the gateway may be offered to another target.
pub struct Upload {
    max_bytes: u64,
    content: Content,
    state: SharedUploadState,
}

#[derive(PartialEq, Eq)]
enum Content {
    None,
    Some,
}

type SharedUploadState = Arc<Mutex<UploadState>>;

struct UploadState {
    status: UploadStatus,
    /// The body, unless a forwarding attempt holds it or has started to read it.
    unread: Option<Incoming>,
}

fn lock(state: &SharedUploadState) -> MutexGuard<'_, UploadState> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Upload {
    pub fn new(body: Incoming, max_bytes: u64) -> Self {
        let content = if body.is_end_stream() { Content::None } else { Content::Some };
        let state = UploadState { status: UploadStatus::WaitingForUpstream, unread: Some(body) };
        Self { max_bytes, content, state: Arc::new(Mutex::new(state)) }
    }

    pub fn has_content(&self) -> bool {
        self.content == Content::Some
    }

    pub fn status(&self) -> UploadStatus {
        lock(&self.state).status
    }

    /// The whole body, or nothing once any of it may have been sent.
    pub fn take_unread(&self) -> Option<UploadBody> {
        let inner = lock(&self.state).unread.take()?;
        Some(UploadBody {
            inner: Some(inner),
            progress: Progress::Untouched,
            remaining_bytes: self.max_bytes,
            state: self.state.clone(),
        })
    }
}

#[derive(PartialEq, Eq)]
enum Progress {
    Untouched,
    Started,
}

/// Request body that fails as soon as it grows beyond the limit. Returns itself to the `Upload`
/// when it is dropped untouched.
pub struct UploadBody {
    inner: Option<Incoming>,
    progress: Progress,
    remaining_bytes: u64,
    state: SharedUploadState,
}

impl UploadBody {
    /// For requests that the gateway makes itself or repeats without a body.
    pub fn empty() -> Self {
        let state = UploadState { status: UploadStatus::WaitingForUpstream, unread: None };
        Self {
            inner: None,
            progress: Progress::Untouched,
            remaining_bytes: 0,
            state: Arc::new(Mutex::new(state)),
        }
    }

    fn set_status(&self, status: UploadStatus) {
        lock(&self.state).status = status;
    }

    fn accept(&mut self, frame: Frame<Bytes>) -> Result<Frame<Bytes>, BoxError> {
        let bytes = frame.data_ref().map_or(0, |data| data.len() as u64);
        match self.remaining_bytes.checked_sub(bytes) {
            Some(remaining) => {
                self.remaining_bytes = remaining;
                self.set_status(UploadStatus::WaitingForUpstream);
                Ok(frame)
            }
            None => {
                self.set_status(UploadStatus::TooLarge);
                Err("request body exceeds the limit".into())
            }
        }
    }
}

impl Drop for UploadBody {
    fn drop(&mut self) {
        if self.progress == Progress::Untouched {
            lock(&self.state).unread = self.inner.take();
        }
    }
}

impl Body for UploadBody {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(mut self: Pin<&mut Self>, context: &mut Context) -> PolledFrame {
        self.progress = Progress::Started;
        self.set_status(UploadStatus::WaitingForClient);
        let Some(inner) = self.inner.as_mut() else {
            return Poll::Ready(None);
        };
        let frame = ready!(Pin::new(inner).poll_frame(context));
        Poll::Ready(match frame {
            Some(Ok(frame)) => Some(self.accept(frame)),
            Some(Err(error)) => {
                self.set_status(UploadStatus::ClientFailed);
                Some(Err(error.into()))
            }
            None => {
                self.set_status(UploadStatus::WaitingForUpstream);
                None
            }
        })
    }

    fn is_end_stream(&self) -> bool {
        self.inner.as_ref().is_none_or(Body::is_end_stream)
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.as_ref().map_or_else(|| SizeHint::with_exact(0), Body::size_hint)
    }
}

/// Response body that fails when the upstream goes silent for too long.
///
/// The headers are already sent by then, so the client sees a cut connection.
pub struct DownloadBody {
    inner: Incoming,
    idle_timeout: Duration,
    /// Names the route in the log.
    route: String,
    /// Runs only while waiting for the upstream, so a slow client is not blamed on it.
    silence: Option<Pin<Box<Sleep>>>,
}

impl DownloadBody {
    pub fn new(inner: Incoming, idle_timeout: Duration, route: String) -> Self {
        Self { inner, idle_timeout, route, silence: None }
    }

    fn cut(&self, reason: BoxError) -> BoxError {
        log::problem(&format!("response cut short on route {}: {reason}", self.route));
        reason
    }

    fn poll_silence(&mut self, context: &mut Context) -> PolledFrame {
        let idle_timeout = self.idle_timeout;
        let silence = self.silence.get_or_insert_with(|| Box::pin(sleep(idle_timeout)));
        ready!(silence.as_mut().poll(context));
        Poll::Ready(Some(Err(self.cut("upstream went silent".into()))))
    }
}

impl Body for DownloadBody {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(mut self: Pin<&mut Self>, context: &mut Context) -> PolledFrame {
        match Pin::new(&mut self.inner).poll_frame(context) {
            Poll::Pending => self.poll_silence(context),
            Poll::Ready(frame) => {
                self.silence = None;
                Poll::Ready(frame.map(|result| result.map_err(|error| self.cut(error.into()))))
            }
        }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}
