//! Path prefix routing.

use hyper::Uri;
use hyper::http::uri::{Authority, PathAndQuery, Scheme};
use serde::Deserialize;

#[cfg(test)]
mod tests;

pub const PREFIX_RULE: &str = "prefix must be a plain path that starts with `/`";
pub const UPSTREAM_RULE: &str = "upstream must look like `http://host:port`, without a path or credentials";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub prefix: PathPrefix,
    upstream: Upstream,
    /// Removes the prefix from the path before forwarding.
    #[serde(default)]
    strip_prefix: bool,
}

/// Stored without a trailing slash, so the catch-all prefix `/` is the empty string.
#[derive(Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct PathPrefix(String);

impl PathPrefix {
    /// Returns what follows the prefix. `/users` covers `/users/1` but not `/users-old`.
    fn remainder<'a>(&self, path: &'a str) -> Option<&'a str> {
        path.strip_prefix(&self.0).filter(|rest| rest.is_empty() || rest.starts_with('/'))
    }
}

impl TryFrom<String> for PathPrefix {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let is_plain_path = text.parse::<PathAndQuery>().is_ok_and(|parsed| parsed.path() == text);
        if !text.starts_with('/') || !is_plain_path || has_dot_segment(&text) {
            return Err(PREFIX_RULE);
        }
        Ok(Self(text.trim_end_matches('/').to_owned()))
    }
}

#[derive(Debug, Deserialize)]
#[serde(try_from = "String")]
struct Upstream(Authority);

impl TryFrom<String> for Upstream {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse::<Uri>()
            .ok()
            .filter(|uri| uri.scheme() == Some(&Scheme::HTTP))
            .filter(|uri| uri.path() == "/" && uri.query().is_none())
            .and_then(|uri| uri.authority().cloned())
            .filter(|authority| !authority.as_str().contains('@'))
            .map(Self)
            .ok_or(UPSTREAM_RULE)
    }
}

impl Route {
    pub fn upstream(&self) -> &Authority {
        &self.upstream.0
    }

    pub fn upstream_uri(&self, requested: &Uri) -> Result<Uri, hyper::http::Error> {
        let path = self.upstream_path(requested.path());
        let path_and_query = match requested.query() {
            Some(query) => format!("{path}?{query}"),
            None => path.to_owned(),
        };
        Uri::builder()
            .scheme(Scheme::HTTP)
            .authority(self.upstream.0.clone())
            .path_and_query(path_and_query)
            .build()
    }

    fn upstream_path<'a>(&self, path: &'a str) -> &'a str {
        if !self.strip_prefix {
            return path;
        }
        match self.prefix.remainder(path) {
            Some(rest) if !rest.is_empty() => rest,
            _ => "/",
        }
    }
}

/// The longest matching prefix wins, whatever the order in the config.
pub fn find<'a>(routes: &'a [Route], path: &str) -> Option<&'a Route> {
    routes
        .iter()
        .filter(|route| route.prefix.remainder(path).is_some())
        .max_by_key(|route| route.prefix.0.len())
}

/// Detects `.` and `..` segments, however often they are percent-encoded and also with path
/// parameters (`..;x`). An upstream that resolves them would leave the matched prefix.
pub fn has_dot_segment(path: &str) -> bool {
    fully_decoded(path).split(|byte| matches!(byte, b'/' | b'\\')).any(|segment| {
        let name = segment.split(|byte| *byte == b';').next();
        matches!(name, Some(b"." | b".."))
    })
}

/// Resolves nested escapes such as `%252e` in one pass, because each decoded byte may complete
/// an earlier escape.
fn fully_decoded(path: &str) -> Vec<u8> {
    let mut decoded = Vec::with_capacity(path.len());
    for byte in path.bytes() {
        decoded.push(byte);
        while let Some(unescaped) = trailing_escape(&decoded) {
            decoded.truncate(decoded.len() - 3);
            decoded.push(unescaped);
        }
    }
    decoded
}

fn trailing_escape(bytes: &[u8]) -> Option<u8> {
    let [.., b'%', high, low] = bytes else {
        return None;
    };
    let value = hex_digit(*high)? * 16 + hex_digit(*low)?;
    u8::try_from(value).ok()
}

fn hex_digit(byte: u8) -> Option<u32> {
    char::from(byte).to_digit(16)
}
