//! Who may connect, and whose word about the client's address counts.

use std::net::{IpAddr, SocketAddr};

use hyper::header::HeaderMap;
use serde::Deserialize;

use crate::headers::FORWARDED_FOR;

#[cfg(test)]
mod tests;

pub const NETWORK_RULE: &str = "addresses must be written like `192.0.2.7` or `10.0.0.0/8`";

/// One address or a block of them.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(try_from = "String")]
pub struct Network {
    address: IpAddr,
    fixed_bits: u32,
}

impl TryFrom<String> for Network {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        parse_network(&text).ok_or(NETWORK_RULE)
    }
}

fn parse_network(text: &str) -> Option<Network> {
    let (address, fixed_bits) = match text.split_once('/') {
        Some((address, bits)) => (address, Some(bits.parse().ok()?)),
        None => (text, None),
    };
    let address: IpAddr = address.parse().ok()?;
    let all_bits = if address.is_ipv4() { u32::BITS } else { u128::BITS };
    let fixed_bits = fixed_bits.unwrap_or(all_bits);
    (fixed_bits <= all_bits).then_some(Network { address, fixed_bits })
}

impl Network {
    pub fn contains(&self, address: IpAddr) -> bool {
        match (self.address, address.to_canonical()) {
            (IpAddr::V4(own), IpAddr::V4(other)) => {
                let differing = own.to_bits() ^ other.to_bits();
                differing.leading_zeros() >= self.fixed_bits
            }
            (IpAddr::V6(own), IpAddr::V6(other)) => {
                let differing = own.to_bits() ^ other.to_bits();
                differing.leading_zeros() >= self.fixed_bits
            }
            _ => false,
        }
    }
}

fn any_contains(networks: &[Network], address: IpAddr) -> bool {
    networks.iter().any(|network| network.contains(address))
}

#[derive(Debug, Default)]
pub struct AddressRules {
    /// Without this list every address is welcome.
    pub allowed: Option<Vec<Network>>,
    /// Wins over `allowed`.
    pub denied: Vec<Network>,
}

impl AddressRules {
    pub fn admit(&self, address: IpAddr) -> bool {
        let is_allowed = self.allowed.as_ref().is_none_or(|allowed| any_contains(allowed, address));
        is_allowed && !any_contains(&self.denied, address)
    }
}

/// Follows `X-Forwarded-For` back from the connection for as long as trusted proxies vouch for it.
/// Anything further left could have been written by the client itself.
pub fn client_behind(peer: IpAddr, headers: &HeaderMap, trusted: &[Network]) -> IpAddr {
    let mut client = peer.to_canonical();
    let values: Vec<&str> =
        headers.get_all(FORWARDED_FOR).iter().map(|value| value.to_str().unwrap_or_default()).collect();
    let mut hops = values.iter().flat_map(|value| value.split(',')).rev();
    while any_contains(trusted, client) {
        match hops.next().and_then(parse_hop) {
            Some(hop) => client = hop,
            None => break,
        }
    }
    client
}

/// Some proxies add the port.
fn parse_hop(text: &str) -> Option<IpAddr> {
    let text = text.trim();
    let address = text.parse().or_else(|_| text.parse::<SocketAddr>().map(|address| address.ip())).ok()?;
    Some(address.to_canonical())
}

pub fn is_trusted(peer: IpAddr, trusted: &[Network]) -> bool {
    any_contains(trusted, peer)
}
