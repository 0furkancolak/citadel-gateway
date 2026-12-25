//! Headers that a route removes from or sets on a message.

use std::collections::BTreeMap;

use hyper::header::{CONTENT_LENGTH, EXPECT, HOST, HeaderMap, HeaderName, HeaderValue};
use serde::Deserialize;

use crate::headers::{self, FORWARDED_FOR, FORWARDED_PROTO};
use crate::keys::API_KEY_HEADER;
use crate::request_id::REQUEST_ID_HEADER;

#[cfg(test)]
mod tests;

pub const HEADER_RULE: &str =
    "header rules need valid names and values, and cannot touch headers that the gateway manages itself";

/// Changing one of these would break the connection or the gateway's own promises.
const MANAGED: [HeaderName; 7] =
    [API_KEY_HEADER, CONTENT_LENGTH, EXPECT, HOST, FORWARDED_FOR, FORWARDED_PROTO, REQUEST_ID_HEADER];

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(try_from = "HeaderRulesConfig")]
pub struct HeaderRules {
    remove: Vec<HeaderName>,
    set: Vec<(HeaderName, HeaderValue)>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HeaderRulesConfig {
    #[serde(default)]
    remove: Vec<String>,
    #[serde(default)]
    set: BTreeMap<String, String>,
}

impl TryFrom<HeaderRulesConfig> for HeaderRules {
    type Error = &'static str;

    fn try_from(config: HeaderRulesConfig) -> Result<Self, Self::Error> {
        let remove: Option<Vec<_>> = config.remove.iter().map(|name| changeable_name(name)).collect();
        let set: Option<Vec<_>> = config
            .set
            .iter()
            .map(|(name, value)| Some((changeable_name(name)?, header_value(value)?)))
            .collect();
        Ok(Self { remove: remove.ok_or(HEADER_RULE)?, set: set.ok_or(HEADER_RULE)? })
    }
}

fn changeable_name(text: &str) -> Option<HeaderName> {
    let name: HeaderName = text.parse().ok()?;
    let is_managed = MANAGED.contains(&name) || headers::is_hop_by_hop(&name);
    (!is_managed).then_some(name)
}

/// Marked as sensitive, because it may be the upstream's password.
fn header_value(text: &str) -> Option<HeaderValue> {
    let mut value: HeaderValue = text.parse().ok()?;
    value.set_sensitive(true);
    Some(value)
}

impl HeaderRules {
    pub fn apply(&self, headers: &mut HeaderMap) {
        for name in &self.remove {
            headers.remove(name);
        }
        for (name, value) in &self.set {
            headers.insert(name, value.clone());
        }
    }
}
