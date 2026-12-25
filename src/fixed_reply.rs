//! A response written down in the config, for routes without an upstream.

use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::header::{CONTENT_TYPE, HeaderValue};
use hyper::{Response, StatusCode};
use serde::Deserialize;

use crate::reply::ReplyBody;

#[cfg(test)]
mod tests;

pub const REPLY_RULE: &str =
    "respond needs a status from 200 to 599, a valid content_type, and no body with status 204, 205 or 304";

const STATUSES: std::ops::RangeInclusive<u16> = 200..=599;
const WITHOUT_BODY: [StatusCode; 3] =
    [StatusCode::NO_CONTENT, StatusCode::RESET_CONTENT, StatusCode::NOT_MODIFIED];

#[derive(Debug, Deserialize)]
#[serde(try_from = "FixedReplyConfig")]
pub struct FixedReply {
    pub status: StatusCode,
    content_type: HeaderValue,
    body: Bytes,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FixedReplyConfig {
    status: u16,
    #[serde(default)]
    body: String,
    #[serde(default = "plain_text")]
    content_type: String,
}

fn plain_text() -> String {
    "text/plain; charset=utf-8".to_owned()
}

impl TryFrom<FixedReplyConfig> for FixedReply {
    type Error = &'static str;

    fn try_from(config: FixedReplyConfig) -> Result<Self, Self::Error> {
        let status = StatusCode::from_u16(config.status).map_err(|_| REPLY_RULE)?;
        let body_is_allowed = config.body.is_empty() || !WITHOUT_BODY.contains(&status);
        if !STATUSES.contains(&config.status) || !body_is_allowed {
            return Err(REPLY_RULE);
        }
        let content_type = config.content_type.parse().map_err(|_| REPLY_RULE)?;
        Ok(Self { status, content_type, body: config.body.into() })
    }
}

impl FixedReply {
    pub fn to_response(&self) -> Response<ReplyBody> {
        let body = Full::from(self.body.clone()).map_err(|never| match never {});
        let mut response = Response::new(body.boxed_unsync());
        *response.status_mut() = self.status;
        if !self.body.is_empty() {
            response.headers_mut().insert(CONTENT_TYPE, self.content_type.clone());
        }
        response
    }
}
