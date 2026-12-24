//! Lets web pages of chosen origins read a route's responses (CORS).

use http_body_util::{BodyExt, Empty};
use hyper::header::{
    ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS,
    ACCESS_CONTROL_ALLOW_ORIGIN, ACCESS_CONTROL_MAX_AGE, ACCESS_CONTROL_REQUEST_HEADERS,
    ACCESS_CONTROL_REQUEST_METHOD, HeaderMap, HeaderValue, ORIGIN, VARY,
};
use hyper::http::uri::Authority;
use hyper::{Method, Request, Response, StatusCode};
use serde::Deserialize;

use crate::reply::ReplyBody;

#[cfg(test)]
mod tests;

pub const ORIGIN_RULE: &str =
    "allowed_origins must list lower case origins such as `https://app.example`, or only `*`";
pub const CREDENTIALS_RULE: &str = "`allow_credentials` needs a list of origins and cannot be used with `*`";

const ANY_ORIGIN: &str = "*";
/// How long a browser may remember a preflight answer.
const PREFLIGHT_LIFETIME_SECONDS: &str = "600";

#[derive(Debug, Deserialize)]
#[serde(try_from = "CorsConfig")]
pub struct CorsPolicy {
    origins: Origins,
    allow_credentials: bool,
}

#[derive(Debug)]
enum Origins {
    Any,
    Listed(Vec<String>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CorsConfig {
    allowed_origins: Vec<String>,
    #[serde(default)]
    allow_credentials: bool,
}

impl TryFrom<CorsConfig> for CorsPolicy {
    type Error = &'static str;

    fn try_from(config: CorsConfig) -> Result<Self, Self::Error> {
        let origins = match config.allowed_origins.as_slice() {
            [only] if only == ANY_ORIGIN => Origins::Any,
            listed if !listed.is_empty() && listed.iter().all(|origin| is_origin(origin)) => {
                Origins::Listed(config.allowed_origins)
            }
            _ => return Err(ORIGIN_RULE),
        };
        if config.allow_credentials && matches!(origins, Origins::Any) {
            return Err(CREDENTIALS_RULE);
        }
        Ok(Self { origins, allow_credentials: config.allow_credentials })
    }
}

/// Browsers send `scheme://host[:port]` in lower case; anything else would never match. The
/// opaque origin `null` is refused, because any page can obtain it with a sandboxed frame.
fn is_origin(text: &str) -> bool {
    let Some((scheme, authority)) = text.split_once("://") else {
        return false;
    };
    let is_plain_authority = authority
        .parse::<Authority>()
        .is_ok_and(|parsed| parsed.as_str() == authority && !parsed.host().is_empty());
    !scheme.is_empty()
        && scheme.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte))
        && is_plain_authority
        && !text.contains(['@', '*'])
        && !text.bytes().any(|byte| byte.is_ascii_uppercase())
}

impl CorsPolicy {
    /// Answers the question a browser asks before the real request. It carries no key, so the
    /// gateway answers it alone. Methods and headers are not restricted here: the key and the
    /// upstream decide about the real request.
    pub fn answer_preflight<B>(&self, request: &Request<B>) -> Option<Response<ReplyBody>> {
        let headers = request.headers();
        let method = headers.get(ACCESS_CONTROL_REQUEST_METHOD)?;
        if request.method() != Method::OPTIONS || self.allowed_origin(headers.get(ORIGIN)?).is_none() {
            return None;
        }
        let mut response = Response::new(Empty::new().map_err(|never| match never {}).boxed_unsync());
        *response.status_mut() = StatusCode::NO_CONTENT;
        let answer = response.headers_mut();
        answer.insert(ACCESS_CONTROL_ALLOW_METHODS, method.clone());
        if let Some(requested) = headers.get(ACCESS_CONTROL_REQUEST_HEADERS) {
            answer.insert(ACCESS_CONTROL_ALLOW_HEADERS, requested.clone());
        }
        answer.insert(ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static(PREFLIGHT_LIFETIME_SECONDS));
        Some(response)
    }

    /// Marks a response as readable for the origin, or not. Replaces what the upstream said, so
    /// that only the gateway's config counts.
    pub fn apply(&self, origin: Option<&HeaderValue>, response: &mut HeaderMap) {
        response.remove(ACCESS_CONTROL_ALLOW_ORIGIN);
        response.remove(ACCESS_CONTROL_ALLOW_CREDENTIALS);
        if matches!(self.origins, Origins::Listed(_)) {
            // Without this a cache could hand one origin's response to another.
            response.append(VARY, HeaderValue::from_static("Origin"));
        }
        let Some(allowed) = origin.and_then(|origin| self.allowed_origin(origin)) else {
            return;
        };
        response.insert(ACCESS_CONTROL_ALLOW_ORIGIN, allowed);
        if self.allow_credentials {
            response.insert(ACCESS_CONTROL_ALLOW_CREDENTIALS, HeaderValue::from_static("true"));
        }
    }

    fn allowed_origin(&self, origin: &HeaderValue) -> Option<HeaderValue> {
        match &self.origins {
            Origins::Any => Some(HeaderValue::from_static(ANY_ORIGIN)),
            Origins::Listed(listed) => listed.iter().any(|entry| origin == entry).then(|| origin.clone()),
        }
    }
}
