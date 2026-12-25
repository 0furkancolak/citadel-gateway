//! Who sends a request, and how it arrived.

use std::net::IpAddr;

use hyper::header::HeaderMap;

use crate::addresses::{self, Network};

#[derive(Debug, Clone, Copy)]
pub struct Peer {
    pub address: IpAddr,
    pub protocol: Protocol,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Http,
    Https,
}

impl Protocol {
    pub fn name(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }
}

/// The sender of one request. Behind a trusted proxy that is not the other end of the connection.
#[derive(Debug, Clone, Copy)]
pub struct Visitor {
    pub peer: Peer,
    pub client: IpAddr,
    pub forwarded_headers: ForwardedHeaders,
}

/// What happens to `X-Forwarded-For` and its relatives that arrive with a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForwardedHeaders {
    Keep,
    /// The peer is known not to be a proxy, so it made them up.
    Drop,
}

impl Visitor {
    /// Without configured proxies nobody is trusted, but the headers are passed on for the
    /// upstream to judge.
    pub fn new(peer: Peer, headers: &HeaderMap, trusted_proxies: Option<&[Network]>) -> Self {
        let trusted = trusted_proxies.unwrap_or_default();
        let keeps_headers = trusted_proxies.is_none() || addresses::is_trusted(peer.address, trusted);
        Self {
            peer,
            client: addresses::client_behind(peer.address, headers, trusted),
            forwarded_headers: if keeps_headers { ForwardedHeaders::Keep } else { ForwardedHeaders::Drop },
        }
    }
}
