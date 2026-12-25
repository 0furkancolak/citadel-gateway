//! Header rules for a proxy (RFC 9110, section 7.6.1).

use hyper::header::{
    CONNECTION, EXPECT, FORWARDED, HOST, HeaderMap, HeaderName, HeaderValue, InvalidHeaderValue,
    PROXY_AUTHENTICATE, PROXY_AUTHORIZATION, TE, TRAILER, TRANSFER_ENCODING, UPGRADE,
};
use hyper::http::uri::Authority;

use crate::keys::API_KEY_HEADER;
use crate::peer::{ForwardedHeaders, Visitor};
use crate::request_id::REQUEST_ID_HEADER;

#[cfg(test)]
mod tests;

pub const FORWARDED_PROTO: HeaderName = HeaderName::from_static("x-forwarded-proto");
pub const FORWARDED_FOR: HeaderName = HeaderName::from_static("x-forwarded-for");

/// Headers in which proxies describe the original request.
const FORWARDED_FAMILY: [HeaderName; 5] = [
    FORWARDED,
    FORWARDED_FOR,
    FORWARDED_PROTO,
    HeaderName::from_static("x-forwarded-host"),
    HeaderName::from_static("x-real-ip"),
];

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

/// Whether proxies use the header to describe the original request.
pub fn is_forwarded_header(name: &HeaderName) -> bool {
    FORWARDED_FAMILY.contains(name)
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
    visitor: &Visitor,
) -> Result<(), InvalidHeaderValue> {
    let request_id = headers.get(REQUEST_ID_HEADER).cloned();
    remove_hop_by_hop(headers);
    if let Some(request_id) = request_id {
        headers.insert(REQUEST_ID_HEADER, request_id);
    }
    headers.remove(API_KEY_HEADER);
    // The gateway itself answers `Expect: 100-continue` when it starts reading the body.
    headers.remove(EXPECT);
    if visitor.forwarded_headers == ForwardedHeaders::Drop {
        for name in FORWARDED_FAMILY {
            headers.remove(name);
        }
    }
    headers.insert(HOST, HeaderValue::from_str(upstream.as_str())?);
    headers.append(FORWARDED_FOR, HeaderValue::from_str(&visitor.peer.address.to_string())?);
    // Kept if present: the client may be a proxy that knows how the original request arrived.
    headers.entry(FORWARDED_PROTO).or_insert(HeaderValue::from_static(visitor.peer.protocol.name()));
    Ok(())
}

/// Hyper assumes that methods such as GET carry no body and would drop it without this header.
pub fn mark_as_chunked(headers: &mut HeaderMap) {
    headers.insert(TRANSFER_ENCODING, HeaderValue::from_static("chunked"));
}
