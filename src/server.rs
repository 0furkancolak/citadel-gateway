//! Accepts connections and shuts down cleanly on Ctrl-C or SIGTERM.

use std::convert::Infallible;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;
use tokio::signal::unix::{Signal, SignalKind, signal};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::sleep;

use crate::client_stream::ClientStream;
use crate::config::Config;
use crate::log;
use crate::proxy::Gateway;

/// Also closes idle keep-alive connections, because the next request's headers never arrive.
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_HEADER_BYTES: usize = 64 * 1024;
/// Running out of file descriptors fails every accept; retrying at once would spin.
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);

pub fn run(config: Config) -> Result<(), String> {
    let runtime = Runtime::new().map_err(|error| format!("cannot start: {error}"))?;
    let outcome = runtime.block_on(serve(config));
    // A DNS lookup that hangs on a blocking thread must not keep the process alive.
    runtime.shutdown_background();
    outcome
}

async fn serve(config: Config) -> Result<(), String> {
    let mut shutdown =
        ShutdownSignals::register().map_err(|error| format!("cannot handle signals: {error}"))?;
    let listener = listen(config.listen)
        .await
        .map_err(|error| format!("cannot listen on {}: {error}", config.listen))?;

    let slots = Arc::new(Semaphore::new(config.max_connections() as usize));
    let stall_limit = config.client_stall_limit();
    let shutdown_timeout = config.shutdown_timeout();
    let gateway = Arc::new(Gateway::new(config));
    let connections = GracefulShutdown::new();
    loop {
        tokio::select! {
            (stream, peer, slot) = accept(&listener, &slots) => {
                let stream = ClientStream::new(stream, stall_limit);
                spawn_connection(stream, peer, slot, &gateway, &connections);
            }
            () = shutdown.received() => break,
        }
    }
    drop(listener);
    drain(connections, shutdown_timeout, shutdown).await;
    Ok(())
}

async fn listen(address: SocketAddr) -> io::Result<TcpListener> {
    let listener = TcpListener::bind(address).await?;
    announce(listener.local_addr()?);
    Ok(listener)
}

fn announce(address: SocketAddr) {
    log::info(&format!("listening on http://{address}"));
    if !address.ip().is_loopback() {
        log::problem("warning: reachable from the network, and API keys travel without TLS");
    }
}

/// Waits for a free slot first, so excess connections queue in the kernel.
async fn accept(
    listener: &TcpListener,
    slots: &Arc<Semaphore>,
) -> (TcpStream, SocketAddr, Option<OwnedSemaphorePermit>) {
    // Acquiring fails only on a closed semaphore, and this one is never closed.
    let slot = slots.clone().acquire_owned().await.ok();
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => return (stream, peer, slot),
            Err(error) => {
                log::problem(&format!("cannot accept a connection: {error}"));
                sleep(ACCEPT_RETRY_DELAY).await;
            }
        }
    }
}

fn spawn_connection(
    stream: ClientStream,
    peer: SocketAddr,
    slot: Option<OwnedSemaphorePermit>,
    gateway: &Arc<Gateway>,
    connections: &GracefulShutdown,
) {
    let gateway = gateway.clone();
    let service = service_fn(move |request| {
        let gateway = gateway.clone();
        async move { Ok::<_, Infallible>(gateway.handle(request, peer.ip()).await) }
    });
    let connection = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_READ_TIMEOUT)
        // The buffer limit alone lets a larger head through when it arrives in few pieces.
        .max_header_size(MAX_HEADER_BYTES)
        .max_buf_size(MAX_HEADER_BYTES)
        .serve_connection(TokioIo::new(stream), service);
    let connection = connections.watch(connection);
    tokio::spawn(async move {
        // Errors here are clients that left or broke the protocol; upstream errors are
        // logged where they happen.
        let _ = connection.await;
        drop(slot);
    });
}

async fn drain(connections: GracefulShutdown, limit: Duration, mut shutdown: ShutdownSignals) {
    log::info("shutting down");
    tokio::select! {
        () = connections.shutdown() => {}
        () = sleep(limit) => log::problem("some requests did not finish in time and were cut"),
        () = shutdown.received() => log::problem("second signal: running requests were cut"),
    }
}

struct ShutdownSignals {
    interrupt: Signal,
    terminate: Signal,
}

impl ShutdownSignals {
    fn register() -> io::Result<Self> {
        Ok(Self { interrupt: signal(SignalKind::interrupt())?, terminate: signal(SignalKind::terminate())? })
    }

    async fn received(&mut self) {
        tokio::select! {
            _ = self.interrupt.recv() => {}
            _ = self.terminate.recv() => {}
        }
    }
}
