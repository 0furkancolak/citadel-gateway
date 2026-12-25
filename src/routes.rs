//! Routing by host and path prefix.

use std::fmt;
use std::num::{NonZeroU32, NonZeroU64};
use std::sync::Arc;
use std::time::Instant;

use hyper::Uri;
use hyper::header::HeaderValue;
use hyper::http::uri::PathAndQuery;
use serde::Deserialize;

use crate::breaker::CircuitBreaker;
use crate::cors::CorsPolicy;
use crate::fixed_reply::FixedReply;
use crate::header_rules::HeaderRules;
use crate::health::HealthCheck;
use crate::hosts::HostName;
use crate::limits::LimitOverrides;
use crate::rate_limit::{RateLimit, TokenBucket};
use crate::targets::{FailurePolicy, Target, Targets, Upstream};

#[cfg(test)]
mod tests;

pub const PREFIX_RULE: &str = "prefix must be a plain path that starts with `/`";
pub const TARGET_RULE: &str =
    "a route needs exactly one of `upstream`, a non-empty `upstreams` list and `respond`";

pub const RETRY_RULE: &str = "retries must be a whole number from 0 to 5";

const MAX_RETRIES: u32 = 5;
/// The length of an escape such as `%2F`.
const ESCAPE_LENGTH: usize = 3;

#[derive(Debug, Deserialize)]
#[serde(try_from = "RouteConfig")]
pub struct Route {
    /// Without a host the route serves every host.
    host: Option<HostName>,
    prefix: PathPrefix,
    pub destination: Destination,
    /// Answers with 503 instead of using the destination.
    pub maintenance: bool,
    /// Removes the prefix from the path before forwarding.
    strip_prefix: bool,
    pub cors: Option<CorsPolicy>,
    /// Lets clients turn a request into a WebSocket connection.
    pub websocket: bool,
    /// Shared by everyone who uses the route.
    pub bucket: Option<Arc<TokenBucket>>,
    /// How often a safe request may be repeated after its target failed to answer it.
    pub retries: u32,
    /// Keeps responses for as long as the upstream allows.
    pub cache: bool,
    pub limits: LimitOverrides,
    pub request_headers: HeaderRules,
    pub response_headers: HeaderRules,
}

#[derive(Debug)]
pub enum Destination {
    Upstream(Targets),
    Reply(FixedReply),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RouteConfig {
    host: Option<HostName>,
    prefix: PathPrefix,
    upstream: Option<Upstream>,
    upstreams: Option<Vec<Upstream>>,
    respond: Option<FixedReply>,
    #[serde(default)]
    maintenance: bool,
    #[serde(default)]
    strip_prefix: bool,
    cors: Option<CorsPolicy>,
    #[serde(default)]
    websocket: bool,
    health_path: Option<String>,
    health_interval_ms: Option<NonZeroU64>,
    health_threshold: Option<NonZeroU32>,
    circuit_breaker: Option<CircuitBreaker>,
    #[serde(default)]
    retries: u32,
    #[serde(default)]
    cache: bool,
    rate_limit: Option<RateLimit>,
    max_body_bytes: Option<u64>,
    upstream_timeout_ms: Option<NonZeroU64>,
    stream_idle_timeout_ms: Option<NonZeroU64>,
    #[serde(default)]
    request_headers: HeaderRules,
    #[serde(default)]
    response_headers: HeaderRules,
}

impl TryFrom<RouteConfig> for Route {
    type Error = &'static str;

    fn try_from(config: RouteConfig) -> Result<Self, Self::Error> {
        let policy = FailurePolicy {
            health_check: HealthCheck::new(
                config.health_path,
                config.health_interval_ms,
                config.health_threshold,
            )?,
            circuit_breaker: config.circuit_breaker,
        };
        let upstreams = config.upstreams.filter(|upstreams| !upstreams.is_empty());
        let destination = match (config.upstream, upstreams, config.respond) {
            (Some(upstream), None, None) => Destination::Upstream(Targets::new(vec![upstream], policy)),
            (None, Some(upstreams), None) => Destination::Upstream(Targets::new(upstreams, policy)),
            (None, None, Some(reply)) => Destination::Reply(reply),
            _ => return Err(TARGET_RULE),
        };
        if config.retries > MAX_RETRIES {
            return Err(RETRY_RULE);
        }
        Ok(Self {
            host: config.host,
            prefix: config.prefix,
            destination,
            maintenance: config.maintenance,
            strip_prefix: config.strip_prefix,
            cors: config.cors,
            websocket: config.websocket,
            bucket: config.rate_limit.map(|limit| Arc::new(TokenBucket::new(limit))),
            retries: config.retries,
            cache: config.cache,
            limits: LimitOverrides {
                max_body_bytes: config.max_body_bytes,
                upstream_timeout_ms: config.upstream_timeout_ms,
                stream_idle_timeout_ms: config.stream_idle_timeout_ms,
            },
            request_headers: config.request_headers,
            response_headers: config.response_headers,
        })
    }
}

/// What tells routes apart, and how they are named in logs.
#[derive(PartialEq, Eq, Hash)]
pub struct RouteName<'a> {
    host: Option<&'a HostName>,
    prefix: &'a PathPrefix,
}

impl fmt::Display for RouteName<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        match self.host {
            Some(host) => write!(formatter, "{host}{}", self.prefix),
            None => write!(formatter, "{}", self.prefix),
        }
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
pub fn normalized(path: &str) -> String {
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
    pub fn name(&self) -> RouteName<'_> {
        RouteName { host: self.host.as_ref(), prefix: &self.prefix }
    }

    pub fn targets(&self) -> Option<&Targets> {
        match &self.destination {
            Destination::Upstream(targets) => Some(targets),
            Destination::Reply(_) => None,
        }
    }

    /// Continues with what is known about the route that this one replaces.
    pub fn keep_state_of(&mut self, old: &Self, now: Instant) {
        if let (Some(old), Some(new)) = (&old.bucket, &mut self.bucket) {
            old.change_limit(new.limit(), now);
            *new = old.clone();
        }
        if let (Destination::Upstream(old), Destination::Upstream(new)) =
            (&old.destination, &mut self.destination)
        {
            new.keep_state_of(old);
        }
    }

    /// The greatest wins if several routes serve a request.
    pub fn precedence(&self) -> (bool, usize) {
        (self.host.is_some(), self.prefix.0.len())
    }

    pub fn strips_prefix(&self) -> bool {
        self.strip_prefix
    }

    /// Whether some path is covered by the route as well as by the prefix.
    pub fn shares_paths_with(&self, prefix: &PathPrefix) -> bool {
        self.prefix.covers(&prefix.0) || prefix.covers(&self.prefix.0)
    }

    fn serves(&self, host: Option<&HostName>, path: &str) -> bool {
        (self.host.is_none() || self.host.as_ref() == host) && self.prefix.covers(path)
    }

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

/// A route for the requested host wins over one for every host, then the longest matching prefix
/// wins, whatever the order in the config.
pub fn find<'a>(routes: &'a [Route], host: Option<&HostName>, path: &str) -> Option<&'a Route> {
    routes.iter().filter(|route| route.serves(host, path)).max_by_key(|route| route.precedence())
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
