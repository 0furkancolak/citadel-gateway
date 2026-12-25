//! What may be stored and reused (RFC 9111). Whenever in doubt the answer is no.

use std::time::Duration;

use hyper::Method;
use hyper::StatusCode;
use hyper::header::{
    AGE, AUTHORIZATION, CACHE_CONTROL, COOKIE, HeaderMap, HeaderName, HeaderValue, IF_MATCH,
    IF_MODIFIED_SINCE, IF_NONE_MATCH, IF_RANGE, IF_UNMODIFIED_SINCE, PRAGMA, RANGE, SET_COOKIE,
    TRANSFER_ENCODING, UPGRADE, VARY,
};
use hyper::http::request::Parts;

use crate::headers;
use crate::request_id::REQUEST_ID_HEADER;

/// Requests with one of these get an answer that is personal, partial or not even a document.
const NEVER_CACHED: [HeaderName; 10] = [
    AUTHORIZATION,
    COOKIE,
    RANGE,
    IF_MATCH,
    IF_NONE_MATCH,
    IF_MODIFIED_SINCE,
    IF_UNMODIFIED_SINCE,
    IF_RANGE,
    UPGRADE,
    TRANSFER_ENCODING,
];

/// Longer promises are not needed, and enormous ones would overflow the clock.
const MAX_LIFETIME: Duration = Duration::from_secs(365 * 24 * 60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheUse {
    None,
    /// The client insists on a new answer, which may serve the requests after it.
    StoreOnly,
    ReadAndStore,
}

impl CacheUse {
    pub fn of(request: &Parts) -> Self {
        let is_plain_get = request.method == Method::GET
            && !NEVER_CACHED.iter().any(|name| request.headers.contains_key(name));
        let directives = Directives::of(&request.headers);
        if !is_plain_get || directives.has("no-store") {
            return Self::None;
        }
        let wants_new_answer = ["no-cache", "max-age", "min-fresh"].iter().any(|name| directives.has(name))
            || request.headers.contains_key(PRAGMA);
        if wants_new_answer { Self::StoreOnly } else { Self::ReadAndStore }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Freshness {
    pub age: Duration,
    pub remaining: Duration,
}

/// Only a lifetime that the upstream states itself counts; nothing is guessed.
pub fn freshness(status: StatusCode, headers: &HeaderMap) -> Option<Freshness> {
    let directives = Directives::of(headers);
    let is_forbidden = ["no-store", "no-cache", "private"].iter().any(|name| directives.has(name));
    if status != StatusCode::OK || is_forbidden || headers.contains_key(SET_COOKIE) {
        return None;
    }
    let lifetime = if directives.has("s-maxage") {
        directives.shortest("s-maxage")?
    } else {
        directives.shortest("max-age")?
    };
    let age = match headers.get(AGE) {
        Some(age) => seconds(age.to_str().ok()?)?,
        None => Duration::ZERO,
    };
    let remaining = lifetime.min(MAX_LIFETIME).checked_sub(age).filter(|remaining| !remaining.is_zero())?;
    Some(Freshness { age, remaining })
}

/// The request headers named by `Vary` with their values, or nothing if the response cannot be
/// matched with later requests.
pub fn varying_headers(
    response: &HeaderMap,
    request: &HeaderMap,
) -> Option<Vec<(HeaderName, Vec<HeaderValue>)>> {
    let mut varying = Vec::new();
    for value in response.get_all(VARY) {
        for name in value.to_str().ok()?.split(',').map(str::trim).filter(|name| !name.is_empty()) {
            // `*` is a valid header name as well.
            let name: HeaderName = name.parse().ok().filter(|_| name != "*")?;
            // The upstream saw the gateway's version of these and not the client's.
            if headers::is_forwarded_header(&name) || name == REQUEST_ID_HEADER {
                return None;
            }
            let values = request.get_all(&name).iter().cloned().collect();
            varying.push((name, values));
        }
    }
    Some(varying)
}

/// The parts of all `Cache-Control` headers. An unreadable header counts as `no-store`.
struct Directives(Vec<String>);

impl Directives {
    fn of(headers: &HeaderMap) -> Self {
        let values = headers.get_all(CACHE_CONTROL).iter();
        let texts = values.map(|value| value.to_str().unwrap_or("no-store"));
        Self(texts.flat_map(|text| text.split(',')).map(|part| part.trim().to_ascii_lowercase()).collect())
    }

    fn arguments<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.0.iter().filter_map(move |directive| {
            let (found, argument) = directive.split_once('=').unwrap_or((directive, ""));
            (found == name).then_some(argument)
        })
    }

    fn has(&self, name: &str) -> bool {
        self.arguments(name).next().is_some()
    }

    /// Nothing if any of the values is malformed.
    fn shortest(&self, name: &str) -> Option<Duration> {
        let durations: Option<Vec<Duration>> = self.arguments(name).map(seconds).collect();
        durations?.into_iter().min()
    }
}

fn seconds(text: &str) -> Option<Duration> {
    let is_number = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    // A number too large to read is still a very long time (RFC 9111, section 1.2.2).
    is_number.then(|| Duration::from_secs(text.parse().unwrap_or(u32::MAX.into())))
}
