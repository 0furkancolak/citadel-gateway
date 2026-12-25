//! Answers produced by the gateway itself.

use std::time::Duration;

use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::header::{CONTENT_TYPE, HeaderValue, RETRY_AFTER, WWW_AUTHENTICATE};
use hyper::{Response, StatusCode};

use crate::body::BoxError;

pub type ReplyBody = UnsyncBoxBody<Bytes, BoxError>;

#[derive(Debug, Clone, Copy)]
pub enum Rejection {
    InvalidPath,
    InvalidBody,
    Unauthorized,
    KeyExpired,
    AddressRefused,
    QuotaUsedUp { retry_after: Duration },
    Forbidden,
    NoRoute,
    ClientTooSlow,
    BodyTooLarge,
    RateLimited { retry_after: Duration },
    UpstreamFailed,
    UpstreamTimedOut,
    Maintenance,
    CircuitOpen { retry_after: Duration },
}

impl Rejection {
    fn status(self) -> StatusCode {
        match self {
            Self::InvalidPath | Self::InvalidBody => StatusCode::BAD_REQUEST,
            Self::Unauthorized | Self::KeyExpired => StatusCode::UNAUTHORIZED,
            Self::Forbidden | Self::AddressRefused => StatusCode::FORBIDDEN,
            Self::NoRoute => StatusCode::NOT_FOUND,
            Self::ClientTooSlow => StatusCode::REQUEST_TIMEOUT,
            Self::BodyTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::RateLimited { .. } | Self::QuotaUsedUp { .. } => StatusCode::TOO_MANY_REQUESTS,
            Self::UpstreamFailed => StatusCode::BAD_GATEWAY,
            Self::UpstreamTimedOut => StatusCode::GATEWAY_TIMEOUT,
            Self::Maintenance | Self::CircuitOpen { .. } => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    fn json(self) -> &'static str {
        match self {
            Self::InvalidPath => r#"{"error":"path contains dot segments"}"#,
            Self::InvalidBody => r#"{"error":"request body could not be read"}"#,
            Self::Unauthorized => r#"{"error":"missing or invalid X-API-Key"}"#,
            Self::KeyExpired => r#"{"error":"this key has expired"}"#,
            Self::AddressRefused => r#"{"error":"this address may not use the gateway"}"#,
            Self::QuotaUsedUp { .. } => r#"{"error":"quota used up"}"#,
            Self::Forbidden => r#"{"error":"this key may not use this path"}"#,
            Self::NoRoute => r#"{"error":"no route for this path"}"#,
            Self::ClientTooSlow => r#"{"error":"request body arrived too slowly"}"#,
            Self::BodyTooLarge => r#"{"error":"request body is too large"}"#,
            Self::RateLimited { .. } => r#"{"error":"rate limit exceeded"}"#,
            Self::UpstreamFailed => r#"{"error":"upstream is unreachable or misbehaving"}"#,
            Self::UpstreamTimedOut => r#"{"error":"upstream did not answer in time"}"#,
            Self::Maintenance => r#"{"error":"this path is under maintenance"}"#,
            Self::CircuitOpen { .. } => {
                r#"{"error":"upstream keeps failing and is left alone for a moment"}"#
            }
        }
    }

    pub fn into_response(self) -> Response<ReplyBody> {
        let mut response = json_response(self.json());
        *response.status_mut() = self.status();
        let headers = response.headers_mut();
        match self {
            Self::Unauthorized | Self::KeyExpired => {
                headers.insert(WWW_AUTHENTICATE, HeaderValue::from_static("ApiKey"));
            }
            Self::RateLimited { retry_after }
            | Self::QuotaUsedUp { retry_after }
            | Self::CircuitOpen { retry_after } => {
                headers.insert(RETRY_AFTER, whole_seconds(retry_after).into());
            }
            _ => {}
        }
        response
    }
}

pub fn healthy() -> Response<ReplyBody> {
    json_response(r#"{"status":"ok"}"#)
}

fn json_response(json: &'static str) -> Response<ReplyBody> {
    let body = Full::from(json).map_err(|never| match never {});
    let mut response = Response::new(body.boxed_unsync());
    response.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    response
}

/// `Retry-After` has no fractions; rounding down would invite a request that fails again.
fn whole_seconds(wait: Duration) -> u64 {
    wait.as_millis().div_ceil(1000).max(1) as u64
}
