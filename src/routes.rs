//! Path prefix routing.

use std::fmt;

use hyper::Uri;
use hyper::header::HeaderValue;
use hyper::http::uri::PathAndQuery;
use serde::Deserialize;

use crate::cors::CorsPolicy;
use crate::targets::{Target, Targets, Upstream};

#[cfg(test)]
mod tests;

pub const PREFIX_RULE: &str = "prefix must be a plain path that starts with `/`";
pub const TARGET_RULE: &str = "a route needs either `upstream` or a non-empty `upstreams` list";

/// The length of an escape such as `%2F`.
const ESCAPE_LENGTH: usize = 3;

#[derive(Debug, Deserialize)]
#[serde(try_from = "RouteConfig")]
pub struct Route {
    pub prefix: PathPrefix,
    pub targets: Targets,
    /// Removes the prefix from the path before forwarding.
    strip_prefix: bool,
    pub cors: Option<CorsPolicy>,
    /// Lets clients turn a request into a WebSocket connection.
    pub websocket: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RouteConfig {
    prefix: PathPrefix,
    upstream: Option<Upstream>,
    upstreams: Option<Vec<Upstream>>,
    #[serde(default)]
    strip_prefix: bool,
    cors: Option<CorsPolicy>,
    #[serde(default)]
    websocket: bool,
}

impl TryFrom<RouteConfig> for Route {
    type Error = &'static str;

    fn try_from(config: RouteConfig) -> Result<Self, Self::Error> {
        let upstreams = match (config.upstream, config.upstreams) {
            (Some(upstream), None) => vec![upstream],
            (None, Some(upstreams)) if !upstreams.is_empty() => upstreams,
            _ => return Err(TARGET_RULE),
        };
        Ok(Self {
            prefix: config.prefix,
            targets: Targets::new(upstreams),
            strip_prefix: config.strip_prefix,
            cors: config.cors,
            websocket: config.websocket,
        })
    }
}

/// Stored normalized and without a trailing slash, so the catch-all prefix `/` is the empty
/// string.
#[derive(Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct PathPrefix(String);

impl PathPrefix {
    /// Returns what follows the prefix, as the client wrote it. `/users` covers `/users/1` but
    /// not `/users-old`.
    fn remainder<'a>(&self, path: &'a str) -> Option<&'a str> {
        let (head, rest) = split_after_segments(path, self.segment_count());
        (normalized(head) == self.0).then_some(rest)
    }

    pub fn covers(&self, path: &str) -> bool {
        self.remainder(path).is_some()
    }

    fn segment_count(&self) -> usize {
        self.0.matches('/').count()
    }
}

impl fmt::Display for PathPrefix {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str(if self.0.is_empty() { "/" } else { &self.0 })
    }
}

/// Splits in front of the slash that starts the segment after the first `count` ones.
fn split_after_segments(path: &str, count: usize) -> (&str, &str) {
    let end = path.match_indices('/').nth(count).map_or(path.len(), |(position, _)| position);
    path.split_at(end)
}

/// Gives equivalent spellings one form (RFC 3986, section 6.2.2): unreserved characters are
/// decoded, all other escapes and non-ASCII bytes are written as upper case escapes. An escaped
/// slash stays escaped, so it never separates segments.
fn normalized(path: &str) -> String {
    let mut output = String::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let Some((&first, after_first)) = rest.split_first() {
        let escaped = leading_escape(rest);
        let byte = escaped.unwrap_or(first);
        let is_unreserved = byte.is_ascii_alphanumeric() || b"-._~".contains(&byte);
        if is_unreserved || (escaped.is_none() && byte.is_ascii()) {
            output.push(char::from(byte));
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
        rest = if escaped.is_some() { &rest[ESCAPE_LENGTH..] } else { after_first };
    }
    output
}

impl TryFrom<String> for PathPrefix {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let is_plain_path = text.parse::<PathAndQuery>().is_ok_and(|parsed| parsed.path() == text);
        if !text.starts_with('/') || !is_plain_path || has_dot_segment(&text) {
            return Err(PREFIX_RULE);
        }
        Ok(Self(normalized(text.trim_end_matches('/'))))
    }
}

impl Route {
    pub fn upstream_uri(&self, requested: &Uri, target: &Target) -> Result<Uri, hyper::http::Error> {
        let path = self.upstream_path(requested.path());
        let path_and_query = match requested.query() {
            Some(query) => format!("{path}?{query}"),
            None => path.to_owned(),
        };
        Uri::builder()
            .scheme(target.scheme().clone())
            .authority(target.authority().clone())
            .path_and_query(path_and_query)
            .build()
    }

    /// Translates a redirect from an upstream that does not know about its stripped prefix.
    /// Only paths are translated: `//host` and full URLs may point anywhere.
    pub fn client_location(&self, location: &HeaderValue) -> Option<HeaderValue> {
        let is_path = location.as_bytes().starts_with(b"/") && !location.as_bytes().starts_with(b"//");
        if !self.strip_prefix || !is_path {
            return None;
        }
        HeaderValue::from_bytes(&[self.prefix.0.as_bytes(), location.as_bytes()].concat()).ok()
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
    routes.iter().filter(|route| route.prefix.covers(path)).max_by_key(|route| route.prefix.0.len())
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
            decoded.truncate(decoded.len() - ESCAPE_LENGTH);
            decoded.push(unescaped);
        }
    }
    decoded
}

fn trailing_escape(bytes: &[u8]) -> Option<u8> {
    bytes.last_chunk::<ESCAPE_LENGTH>().and_then(|escape| leading_escape(escape))
}

fn leading_escape(bytes: &[u8]) -> Option<u8> {
    let [b'%', high, low, ..] = bytes else {
        return None;
    };
    let value = hex_digit(*high)? * 16 + hex_digit(*low)?;
    u8::try_from(value).ok()
}

fn hex_digit(byte: u8) -> Option<u32> {
    char::from(byte).to_digit(16)
}
