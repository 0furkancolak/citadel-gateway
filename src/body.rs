//! Streaming bodies. Neither direction is buffered; each wrapper enforces one limit.

use std::error::Error;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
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

#[derive(Clone)]
pub struct UploadMonitor(Arc<Mutex<UploadStatus>>);

impl UploadMonitor {
    pub fn status(&self) -> UploadStatus {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, status: UploadStatus) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = status;
    }
}

/// Request body that fails as soon as it grows beyond the limit.
pub struct UploadBody {
    inner: Incoming,
    remaining_bytes: u64,
    monitor: UploadMonitor,
}

impl UploadBody {
    pub fn new(inner: Incoming, max_bytes: u64) -> (Self, UploadMonitor) {
        let status = Arc::new(Mutex::new(UploadStatus::WaitingForUpstream));
        let monitor = UploadMonitor(status);
        let body = Self { inner, remaining_bytes: max_bytes, monitor: monitor.clone() };
        (body, monitor)
    }

    fn accept(&mut self, frame: Frame<Bytes>) -> Result<Frame<Bytes>, BoxError> {
        let bytes = frame.data_ref().map_or(0, |data| data.len() as u64);
        match self.remaining_bytes.checked_sub(bytes) {
            Some(remaining) => {
                self.remaining_bytes = remaining;
                self.monitor.set(UploadStatus::WaitingForUpstream);
                Ok(frame)
            }
            None => {
                self.monitor.set(UploadStatus::TooLarge);
                Err("request body exceeds the limit".into())
            }
        }
    }
}

impl Body for UploadBody {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(mut self: Pin<&mut Self>, context: &mut Context) -> PolledFrame {
        self.monitor.set(UploadStatus::WaitingForClient);
        let frame = ready!(Pin::new(&mut self.inner).poll_frame(context));
        Poll::Ready(match frame {
            Some(Ok(frame)) => Some(self.accept(frame)),
            Some(Err(error)) => {
                self.monitor.set(UploadStatus::ClientFailed);
                Some(Err(error.into()))
            }
            None => {
                self.monitor.set(UploadStatus::WaitingForUpstream);
                None
            }
        })
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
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
