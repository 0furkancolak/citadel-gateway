//! WebSocket: after an agreed upgrade the gateway only moves bytes between both sides.

use http_body_util::{BodyExt, Empty};
use hyper::header::{CONNECTION, CONTENT_LENGTH, HeaderMap, HeaderValue, UPGRADE};
use hyper::http::request::Parts;
use hyper::upgrade::{OnUpgrade, Upgraded};
use hyper::{Method, Response, StatusCode, Version};
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncWriteExt, copy, split};

use crate::headers;
use crate::reply::ReplyBody;

const PROTOCOL: &str = "websocket";

/// Returns the client's side of the future tunnel if the request asks for one.
pub fn requested_upgrade(request: &mut Parts) -> Option<OnUpgrade> {
    let asks_for_websocket = request.method == Method::GET
        && request.version == Version::HTTP_11
        && names_websocket(&request.headers);
    asks_for_websocket.then(|| request.extensions.remove::<OnUpgrade>()).flatten()
}

fn names_websocket(headers: &HeaderMap) -> bool {
    let is_websocket = headers
        .get(UPGRADE)
        .and_then(|protocol| protocol.to_str().ok())
        .is_some_and(|protocol| protocol.eq_ignore_ascii_case(PROTOCOL));
    is_websocket && headers::named_by_connection(headers).contains(&UPGRADE)
}

/// The upgrade is agreed hop by hop, so the gateway states it anew on both connections.
pub fn announce_upgrade(headers: &mut HeaderMap) {
    headers.insert(CONNECTION, HeaderValue::from_static("Upgrade"));
    headers.insert(UPGRADE, HeaderValue::from_static(PROTOCOL));
}

/// Joins both sides if the upstream really switched to WebSocket.
pub fn accept_upgrade<B>(client: OnUpgrade, mut answer: Response<B>) -> Option<Response<ReplyBody>> {
    if answer.status() != StatusCode::SWITCHING_PROTOCOLS || !names_websocket(answer.headers()) {
        return None;
    }
    tokio::spawn(run_tunnel(client, hyper::upgrade::on(&mut answer)));
    let mut response = answer.map(|_| Empty::new().map_err(|never| match never {}).boxed_unsync());
    headers::remove_hop_by_hop(response.headers_mut());
    response.headers_mut().remove(CONTENT_LENGTH);
    announce_upgrade(response.headers_mut());
    Some(response)
}

/// Fails quietly: by now both sides know from their closed connection.
async fn run_tunnel(client: OnUpgrade, upstream: OnUpgrade) {
    if let Ok((client, upstream)) = tokio::try_join!(client, upstream) {
        relay(client, upstream).await;
    }
}

/// Ends as soon as one side closes: WebSocket has its own closing handshake, so nothing of
/// value follows. Silence is ended by the stall limit of the client connection.
async fn relay(client: Upgraded, upstream: Upgraded) {
    let (mut from_client, mut to_client) = split(TokioIo::new(client));
    let (mut from_upstream, mut to_upstream) = split(TokioIo::new(upstream));
    tokio::select! {
        _ = copy(&mut from_client, &mut to_upstream) => {}
        _ = copy(&mut from_upstream, &mut to_client) => {}
    }
    let _ = to_client.shutdown().await;
}
