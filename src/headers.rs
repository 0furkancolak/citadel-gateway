//! Header rules for a proxy (RFC 9110, section 7.6.1).

use hyper::header::{
    CONNECTION, EXPECT, HOST, HeaderMap, HeaderName, HeaderValue, InvalidHeaderValue, PROXY_AUTHENTICATE,
    PROXY_AUTHORIZATION, TE, TRAILER, TRANSFER_ENCODING, UPGRADE,
};
use hyper::http::uri::Authority;

use crate::keys::API_KEY_HEADER;
use crate::peer::Peer;

#[cfg(test)]
mod tests;

pub const FORWARDED_PROTO: HeaderName = HeaderName::from_static("x-forwarded-proto");
pub const FORWARDED_FOR: HeaderName = HeaderName::from_static("x-forwarded-for");

const HOP_BY_HOP: [HeaderName; 9] = [
    CONNECTION,
    HeaderName::from_static("keep-alive"),
    HeaderName::from_static("proxy-connection"),
    PROXY_AUTHENTICATE,
    PROXY_AUTHORIZATION,
    TE,
    TRAILER,
    TRANSFER_ENCODING,
    UPGRADE,
];

pub fn is_hop_by_hop(name: &HeaderName) -> bool {
    HOP_BY_HOP.contains(name)
}

/// Removes headers that describe a single connection, including those `Connection` names.
pub fn remove_hop_by_hop(headers: &mut HeaderMap) {
    for name in named_by_connection(headers) {
        headers.remove(name);
    }
    for name in HOP_BY_HOP {
        headers.remove(name);
    }
}

pub fn named_by_connection(headers: &HeaderMap) -> Vec<HeaderName> {
    headers
        .get_all(CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|name| name.trim().parse().ok())
        .collect()
}

pub fn prepare_for_upstream(
    headers: &mut HeaderMap,
    upstream: &Authority,
    peer: Peer,
) -> Result<(), InvalidHeaderValue> {
    remove_hop_by_hop(headers);
    headers.remove(API_KEY_HEADER);
    // The gateway itself answers `Expect: 100-continue` when it starts reading the body.
    headers.remove(EXPECT);
    headers.insert(HOST, HeaderValue::from_str(upstream.as_str())?);
    headers.append(FORWARDED_FOR, HeaderValue::from_str(&peer.address.to_string())?);
    // Kept if present: the client may be a proxy that knows how the original request arrived.
    headers.entry(FORWARDED_PROTO).or_insert(HeaderValue::from_static(peer.protocol.name()));
    Ok(())
}

/// Hyper assumes that methods such as GET carry no body and would drop it without this header.
pub fn mark_as_chunked(headers: &mut HeaderMap) {
    headers.insert(TRANSFER_ENCODING, HeaderValue::from_static("chunked"));
}
