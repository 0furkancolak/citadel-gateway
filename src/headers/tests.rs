use std::net::Ipv4Addr;

use super::*;
use crate::peer::{Peer, Protocol};

fn headers(entries: &[(&'static str, &'static str)]) -> HeaderMap {
    let entries =
        entries.iter().map(|(name, value)| (HeaderName::from_static(name), HeaderValue::from_static(value)));
    entries.collect()
}

#[test]
fn standard_and_nominated_hop_by_hop_headers_are_removed() {
    let mut headers = headers(&[
        ("connection", "close, X-Private"),
        ("connection", "x-other"),
        ("keep-alive", "timeout=5"),
        ("proxy-authorization", "Basic abc"),
        ("te", "trailers"),
        ("transfer-encoding", "chunked"),
        ("upgrade", "websocket"),
        ("x-private", "1"),
        ("x-other", "2"),
        ("x-kept", "3"),
    ]);
    remove_hop_by_hop(&mut headers);
    assert_eq!(headers.len(), 1);
    assert_eq!(headers["x-kept"], "3");
}

#[test]
fn malformed_connection_values_are_tolerated() {
    let mut headers = headers(&[("connection", ", ,bad name,x-a"), ("x-a", "1")]);
    remove_hop_by_hop(&mut headers);
    assert!(headers.is_empty());
}

#[test]
fn upstream_request_gets_its_own_host_and_the_peer_address_but_no_key() {
    let mut headers = headers(&[
        ("host", "gateway.example"),
        ("x-api-key", "secret"),
        ("expect", "100-continue"),
        ("authorization", "Bearer for-upstream"),
        ("x-forwarded-for", "10.0.0.1"),
    ]);
    let upstream = Authority::from_static("up:81");
    let peer = Peer { address: Ipv4Addr::LOCALHOST.into(), protocol: Protocol::Https };
    let visitor = Visitor::new(peer, &headers, None);
    prepare_for_upstream(&mut headers, &upstream, &visitor).unwrap();

    assert_eq!(headers["host"], "up:81");
    assert_eq!(headers["x-forwarded-proto"], "https");
    assert_eq!(headers["authorization"], "Bearer for-upstream");
    assert!(!headers.contains_key("x-api-key"));
    assert!(!headers.contains_key("expect"));
    let forwarded: Vec<_> = headers.get_all("x-forwarded-for").iter().collect();
    assert_eq!(forwarded, ["10.0.0.1", "127.0.0.1"]);
}

#[test]
fn a_peer_that_is_no_trusted_proxy_cannot_pretend_to_be_one() {
    let mut headers = headers(&[
        ("x-forwarded-for", "10.0.0.1"),
        ("x-forwarded-proto", "https"),
        ("x-forwarded-host", "admin.example"),
        ("x-real-ip", "10.0.0.1"),
        ("forwarded", "for=10.0.0.1"),
    ]);
    let peer = Peer { address: Ipv4Addr::LOCALHOST.into(), protocol: Protocol::Http };
    let visitor = Visitor::new(peer, &headers, Some(&[]));
    prepare_for_upstream(&mut headers, &Authority::from_static("up:81"), &visitor).unwrap();
    assert_eq!(headers.get_all("x-forwarded-for").iter().collect::<Vec<_>>(), ["127.0.0.1"]);
    assert_eq!(headers["x-forwarded-proto"], "http");
    for name in ["x-forwarded-host", "x-real-ip", "forwarded"] {
        assert!(!headers.contains_key(name), "{name}");
    }
}

#[test]
fn the_request_id_reaches_the_upstream_even_if_the_client_calls_it_hop_by_hop() {
    let mut headers = headers(&[("connection", "x-request-id"), ("x-request-id", "trace-1")]);
    let peer = Peer { address: Ipv4Addr::LOCALHOST.into(), protocol: Protocol::Http };
    let visitor = Visitor::new(peer, &headers, None);
    prepare_for_upstream(&mut headers, &Authority::from_static("up:81"), &visitor).unwrap();
    assert_eq!(headers["x-request-id"], "trace-1");
}
