//! Hands out the metrics on an address of their own, which only this machine can reach.

use std::convert::Infallible;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use http_body_util::Full;
use hyper::body::{Bytes, Incoming};
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::{Deserialize, Deserializer, de::Error};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::time::sleep;

use crate::hosts::HostName;
use crate::live::LiveGateway;
use crate::log;

pub const METRICS_RULE: &str =
    "metrics_listen must be an address of this machine only, such as 127.0.0.1:9464";

const PATH: &str = "/metrics";
const MAX_CONNECTIONS: usize = 16;
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(5);
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);

/// Key names and traffic are nobody else's business, and there is no key check here.
pub fn local_address<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<SocketAddr>, D::Error> {
    let address: Option<SocketAddr> = String::deserialize(deserializer)?.parse().ok();
    match address {
        Some(address) if address.ip().is_loopback() => Ok(Some(address)),
        _ => Err(D::Error::custom(METRICS_RULE)),
    }
}

pub async fn start(address: SocketAddr, gateway: Arc<LiveGateway>) -> io::Result<()> {
    let listener = TcpListener::bind(address).await?;
    log::info(&format!("metrics on http://{}{PATH}", listener.local_addr()?));
    tokio::spawn(accept_connections(listener, gateway));
    Ok(())
}

async fn accept_connections(listener: TcpListener, gateway: Arc<LiveGateway>) {
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let slot = slots.clone().acquire_owned().await.ok();
        let Ok((stream, _)) = listener.accept().await else {
            sleep(ACCEPT_RETRY_DELAY).await;
            continue;
        };
        let gateway = gateway.clone();
        tokio::spawn(async move {
            serve(stream, gateway).await;
            drop(slot);
        });
    }
}

async fn serve(stream: TcpStream, gateway: Arc<LiveGateway>) {
    let service = service_fn(move |request| {
        let response = answer(&request, &gateway);
        async move { Ok::<_, Infallible>(response) }
    });
    // A failed connection is the reader's problem; it will ask again.
    let _ = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_READ_TIMEOUT)
        .keep_alive(false)
        .serve_connection(TokioIo::new(stream), service)
        .await;
}

fn answer(request: &Request<Incoming>, gateway: &LiveGateway) -> Response<Full<Bytes>> {
    if !names_this_machine(request) {
        return plain(StatusCode::FORBIDDEN, String::new());
    }
    if request.uri().path() != PATH {
        return plain(StatusCode::NOT_FOUND, String::new());
    }
    if request.method() != Method::GET {
        return plain(StatusCode::METHOD_NOT_ALLOWED, String::new());
    }
    plain(StatusCode::OK, gateway.current().metrics_text())
}

/// A web page can point its own domain at this address and read the answer, but it cannot change
/// the host name that the browser sends.
fn names_this_machine(request: &Request<Incoming>) -> bool {
    HostName::requested_by(request.uri(), request.headers()).is_some_and(|host| {
        let host = host.to_string();
        host == "localhost" || host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok()
    })
}

fn plain(status: StatusCode, text: String) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::from(text));
    *response.status_mut() = status;
    let content_type = HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8");
    response.headers_mut().insert(CONTENT_TYPE, content_type);
    response
}
