//! The host name a request is meant for.

use std::fmt;

use hyper::Uri;
use hyper::header::{HOST, HeaderMap};
use hyper::http::uri::Authority;
use serde::Deserialize;

#[cfg(test)]
mod tests;

pub const HOST_RULE: &str = "host must be a plain host name such as `api.example`, without a port";

/// Stored in lower case and without the trailing dot of a fully qualified name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct HostName(String);

impl HostName {
    /// A full URL in the request line wins over the header (RFC 9112, section 3.2.2). Without
    /// exactly one usable name the request belongs to no host.
    pub fn requested_by(uri: &Uri, headers: &HeaderMap) -> Option<Self> {
        if let Some(authority) = uri.authority() {
            return Some(Self::of(authority));
        }
        let mut values = headers.get_all(HOST).iter();
        let authority: Authority = values.next()?.to_str().ok()?.parse().ok()?;
        values.next().is_none().then(|| Self::of(&authority))
    }

    fn of(authority: &Authority) -> Self {
        let host = authority.host();
        Self(host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase())
    }
}

impl TryFrom<String> for HostName {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse::<Authority>()
            .ok()
            .filter(|authority| authority.host() == text && !text.contains('*'))
            .map(|authority| Self::of(&authority))
            .ok_or(HOST_RULE)
    }
}

impl fmt::Display for HostName {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}
