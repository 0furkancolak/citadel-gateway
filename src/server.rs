//! Accepts connections, and reloads or shuts down cleanly when a signal asks for it.

use std::convert::Infallible;
use std::io;
use std::net::SocketAddr;
use std::path::Path;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{MissedTickBehavior, interval, sleep, timeout};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

use crate::client_stream::ClientStream;
use crate::config::{self, Config};
use crate::connections::{Connections, OpenConnection};
use crate::live::LiveGateway;
use crate::log;
use crate::metrics_server;
use crate::open_files;
use crate::peer::{Peer, Protocol};
use crate::signals::{Demand, Signals};

/// Also closes idle keep-alive connections, because the next request's headers never arrive.
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_HEADER_BYTES: usize = 64 * 1024;
/// Running out of file descriptors fails every accept; retrying at once would spin.
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);
/// Bounds how long a client may hold a connection without having sent anything useful.
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// How often watched files are looked at and used quotas are saved. A changed file takes effect at
/// the second look.
const FILE_WORK_INTERVAL: Duration = Duration::from_secs(1);

pub fn run(config_path: &Path) -> Result<(), String> {
    let config = config::load(config_path)?;
    let runtime = Runtime::new().map_err(|error| format!("cannot start: {error}"))?;
    let outcome = runtime.block_on(serve(config_path, config));
    // A DNS lookup that hangs on a blocking thread must not keep the process alive.
    runtime.shutdown_background();
    outcome
}

async fn serve(config_path: &Path, config: Config) -> Result<(), String> {
    let mut signals = Signals::register().map_err(|error| format!("cannot handle signals: {error}"))?;
    let (address, protocol) = (config.listen, config.protocol());
    let max_connections = config.max_connections();
    open_files::make_room_for(max_connections);
    let metrics_address = config.metrics_listen;
    let gateway = Arc::new(LiveGateway::start(config_path.to_owned(), config)?);
    if let Some(address) = metrics_address {
        metrics_server::start(address, gateway.clone())
            .await
            .map_err(|error| format!("cannot listen on {address}: {error}"))?;
    }
    let listener =
        listen(address, protocol).await.map_err(|error| format!("cannot listen on {address}: {error}"))?;

    let slots = Arc::new(Semaphore::new(max_connections as usize));
    let mut file_work = interval(FILE_WORK_INTERVAL);
    file_work.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let connections = Connections::new();
    loop {
        tokio::select! {
            (stream, peer, slot) = accept(&listener, &slots) => {
                let stream = ClientStream::new(stream, slot, gateway.current().client_stall_limit);
                let peer = Peer { address: peer.ip(), protocol };
                spawn_connection(stream, peer, &gateway, connections.open());
            }
            _ = file_work.tick() => do_file_work(&gateway),
            demand = signals.next() => match demand {
                #[cfg(unix)]
                Demand::ReloadConfig => gateway.reload(),
                Demand::Stop => break,
            },
        }
    }
    drop(listener);
    drain(connections, gateway.current().shutdown_timeout, signals).await;
    gateway.current().save_usage();
    Ok(())
}

fn do_file_work(gateway: &LiveGateway) {
    gateway.check_files();
    let gateway = gateway.current();
    if gateway.counts_usage() {
        tokio::task::spawn_blocking(move || gateway.save_usage());
    }
}

async fn listen(address: SocketAddr, protocol: Protocol) -> io::Result<TcpListener> {
    let listener = TcpListener::bind(address).await?;
    announce(listener.local_addr()?, protocol);
    Ok(listener)
}

fn announce(address: SocketAddr, protocol: Protocol) {
    match protocol {
        Protocol::Https => log::info(&format!("listening on https://{address}")),
        Protocol::Http => {
            log::info(&format!("listening on http://{address}"));
            if !address.ip().is_loopback() {
                log::problem("warning: reachable from the network, and API keys travel without TLS");
            }
        }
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

fn spawn_connection(stream: ClientStream, peer: Peer, gateway: &Arc<LiveGateway>, mut open: OpenConnection) {
    let gateway = gateway.clone();
    tokio::spawn(async move {
        match gateway.tls_acceptor() {
            None => serve_http(stream, peer, gateway, &mut open).await,
            Some(acceptor) => {
                if let Some(stream) = encrypt(stream, &acceptor, &mut open).await {
                    serve_http(stream, peer, gateway, &mut open).await;
                }
            }
        }
        drop(open);
    });
}

async fn encrypt(
    stream: ClientStream,
    acceptor: &TlsAcceptor,
    open: &mut OpenConnection,
) -> Option<TlsStream<ClientStream>> {
    let handshake = timeout(TLS_HANDSHAKE_TIMEOUT, acceptor.accept(stream));
    let problem = tokio::select! {
        () = open.asked_to_finish() => return None,
        outcome = handshake => match outcome {
            Ok(Ok(stream)) => return Some(stream),
            Ok(Err(error)) => error.to_string(),
            Err(_) => "the client took too long".to_owned(),
        },
    };
    log::problem(&format!("TLS handshake failed: {problem}"));
    None
}

async fn serve_http(
    stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    peer: Peer,
    gateway: Arc<LiveGateway>,
    open: &mut OpenConnection,
) {
    let service = service_fn(move |request| {
        let gateway = gateway.clone();
        async move { Ok::<_, Infallible>(gateway.current().handle(request, peer).await) }
    });
    let connection = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_READ_TIMEOUT)
        // The buffer limit alone lets a larger head through when it arrives in few pieces.
        .max_header_size(MAX_HEADER_BYTES)
        .max_buf_size(MAX_HEADER_BYTES)
        .serve_connection(TokioIo::new(stream), service)
        .with_upgrades();
    let mut connection = pin!(connection);
    // Errors here are clients that left or broke the protocol; upstream errors are
    // logged where they happen.
    tokio::select! {
        _ = connection.as_mut() => return,
        () = open.asked_to_finish() => connection.as_mut().graceful_shutdown(),
    }
    let _ = connection.await;
}

async fn drain(connections: Connections, limit: Duration, mut signals: Signals) {
    log::info("shutting down");
    tokio::select! {
        () = connections.finish() => {}
        () = sleep(limit) => log::problem("some requests did not finish in time and were cut"),
        () = signals.stop() => log::problem("second signal: running requests were cut"),
    }
}
