//! The client side of a connection: drops stalled clients and closes without losing the last
//! response.
//!
//! When a request is refused before its body is read (401, 413, 429), closing the socket at
//! once makes the kernel send a reset, and the client may never see the answer. Reading and
//! discarding for a short while after the shutdown avoids that.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::OwnedSemaphorePermit;
use tokio::time::{Instant, Sleep, sleep};

const LINGER: Duration = Duration::from_secs(2);
const DISCARD_BUFFER_BYTES: usize = 8 * 1024;

pub struct ClientStream {
    stream: TcpStream,
    /// Given back when the connection is over, which for a WebSocket is long after its request.
    _slot: Option<OwnedSemaphorePermit>,
    stall_limit: Duration,
    /// Postponed whenever a byte moves in either direction.
    stall_deadline: Pin<Box<Sleep>>,
    /// Set once our side is shut down.
    linger_deadline: Option<Pin<Box<Sleep>>>,
}

impl ClientStream {
    pub fn new(stream: TcpStream, slot: Option<OwnedSemaphorePermit>, stall_limit: Duration) -> Self {
        Self {
            stream,
            _slot: slot,
            stall_limit,
            stall_deadline: Box::pin(sleep(stall_limit)),
            linger_deadline: None,
        }
    }

    /// Fails a stalled connection. Hyper flushes on every wake-up, so checking there covers
    /// even the moments when it neither reads nor writes.
    fn check_stall(&mut self, context: &mut Context) -> io::Result<()> {
        match self.stall_deadline.as_mut().poll(context) {
            Poll::Ready(()) => Err(io::ErrorKind::TimedOut.into()),
            Poll::Pending => Ok(()),
        }
    }

    fn postpone_stall(&mut self) {
        self.stall_deadline.as_mut().reset(Instant::now() + self.stall_limit);
    }

    fn after_write(
        &mut self,
        context: &mut Context,
        written: Poll<io::Result<usize>>,
    ) -> Poll<io::Result<usize>> {
        match written {
            Poll::Ready(result) => {
                self.postpone_stall();
                Poll::Ready(result)
            }
            Poll::Pending => {
                self.check_stall(context)?;
                Poll::Pending
            }
        }
    }

    /// Resolves when the client has closed its side or its connection failed.
    fn poll_discard(&mut self, context: &mut Context) -> Poll<()> {
        let mut storage = [0; DISCARD_BUFFER_BYTES];
        loop {
            let mut buffer = ReadBuf::new(&mut storage);
            let result = ready!(Pin::new(&mut self.stream).poll_read(context, &mut buffer));
            if result.is_err() || buffer.filled().is_empty() {
                return Poll::Ready(());
            }
        }
    }
}

impl AsyncRead for ClientStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context,
        buffer: &mut ReadBuf,
    ) -> Poll<io::Result<()>> {
        match Pin::new(&mut self.stream).poll_read(context, buffer) {
            Poll::Ready(result) => {
                self.postpone_stall();
                Poll::Ready(result)
            }
            Poll::Pending => {
                self.check_stall(context)?;
                Poll::Pending
            }
        }
    }
}

impl AsyncWrite for ClientStream {
    fn poll_write(mut self: Pin<&mut Self>, context: &mut Context, bytes: &[u8]) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write(context, bytes);
        self.after_write(context, written)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        context: &mut Context,
        buffers: &[io::IoSlice],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write_vectored(context, buffers);
        self.after_write(context, written)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context) -> Poll<io::Result<()>> {
        self.check_stall(context)?;
        Pin::new(&mut self.stream).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context) -> Poll<io::Result<()>> {
        if self.linger_deadline.is_none() {
            ready!(Pin::new(&mut self.stream).poll_shutdown(context))?;
        }
        let deadline = self.linger_deadline.get_or_insert_with(|| Box::pin(sleep(LINGER)));
        if deadline.as_mut().poll(context).is_ready() {
            return Poll::Ready(Ok(()));
        }
        self.poll_discard(context).map(Ok)
    }
}
