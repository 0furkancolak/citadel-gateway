//! Reads the TOML config and rejects anything the gateway could not honour.

use std::collections::HashSet;
use std::fs;
use std::hash::Hash;
use std::net::SocketAddr;
use std::num::{NonZeroU32, NonZeroU64};
use std::path::Path;
use std::time::Duration;

use serde::de::{Deserialize, Deserializer, Error};

use crate::cors::{CREDENTIALS_RULE, ORIGIN_RULE};
use crate::keys::{HASH_RULE, KeyHash};
use crate::rate_limit::{RATE_RULE, RateLimit};
use crate::routes::{PREFIX_RULE, PathPrefix, Route, TARGET_RULE};
use crate::targets::UPSTREAM_RULE;

#[cfg(test)]
mod tests;

const LISTEN_RULE: &str = "listen must be an IP address and port, such as 127.0.0.1:8080";

/// Top-level sections without a default. A missing one has no line to point at.
const REQUIRED_SECTIONS: [&str; 3] = ["rate_limit", "keys", "routes"];

/// Our own explanations, which never quote the file.
const RULES: [&str; 8] = [
    LISTEN_RULE,
    HASH_RULE,
    RATE_RULE,
    PREFIX_RULE,
    UPSTREAM_RULE,
    TARGET_RULE,
    ORIGIN_RULE,
    CREDENTIALS_RULE,
];

const FIELDS: [&str; 24] = [
    "listen",
    "max_connections",
    "max_body_bytes",
    "upstream_timeout_ms",
    "stream_idle_timeout_ms",
    "shutdown_timeout_ms",
    "rate_limit",
    "requests_per_second",
    "burst",
    "keys",
    "name",
    "sha256",
    "routes",
    "prefix",
    "upstream",
    "upstreams",
    "strip_prefix",
    "allowed_prefixes",
    "failed_key_limit",
    "health_check",
    "cors",
    "allowed_origins",
    "allow_credentials",
    "websocket",
];

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_listen", deserialize_with = "listen_address")]
    pub listen: SocketAddr,
    #[serde(default = "default_max_connections")]
    max_connections: NonZeroU32,
    #[serde(default = "default_max_body_bytes")]
    pub max_body_bytes: u64,
    #[serde(default = "default_upstream_timeout_ms")]
    upstream_timeout_ms: NonZeroU64,
    #[serde(default = "default_stream_idle_timeout_ms")]
    stream_idle_timeout_ms: NonZeroU64,
    #[serde(default = "default_shutdown_timeout_ms")]
    shutdown_timeout_ms: NonZeroU64,
    pub rate_limit: RateLimit,
    /// Limits wrong keys per client address. Off unless configured, because behind another
    /// proxy all clients share one address.
    pub failed_key_limit: Option<RateLimit>,
    /// Answers `/healthz` without a key.
    #[serde(default = "enabled")]
    pub health_check: bool,
    pub keys: Vec<KeyConfig>,
    pub routes: Vec<Route>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyConfig {
    pub name: String,
    pub sha256: KeyHash,
    /// Replaces the global limit for this key.
    pub rate_limit: Option<RateLimit>,
    /// Without this list the key may use every route.
    pub allowed_prefixes: Option<Vec<PathPrefix>>,
}

impl Config {
    pub fn max_connections(&self) -> u32 {
        self.max_connections.get()
    }

    /// Longest wait from forwarding a request until the upstream sends response headers.
    pub fn upstream_timeout(&self) -> Duration {
        Duration::from_millis(self.upstream_timeout_ms.get())
    }

    /// Longest silence allowed inside a streamed response.
    pub fn stream_idle_timeout(&self) -> Duration {
        Duration::from_millis(self.stream_idle_timeout_ms.get())
    }

    /// Longest time a client connection may move no byte. Every legitimate silence ends sooner:
    /// the upstream timeout bounds the wait for a response, the idle timeout each gap in it.
    pub fn client_stall_limit(&self) -> Duration {
        self.upstream_timeout().saturating_add(self.stream_idle_timeout())
    }

    /// Longest wait for running requests after a termination signal.
    pub fn shutdown_timeout(&self) -> Duration {
        Duration::from_millis(self.shutdown_timeout_ms.get())
    }

    fn validate(&self) -> Result<(), String> {
        require_non_empty("keys", &self.keys)?;
        require_non_empty("routes", &self.routes)?;
        if self.keys.iter().any(|key| !is_printable_name(&key.name)) {
            return Err("key names must be non-empty printable text".to_owned());
        }
        for key in &self.keys {
            if key.allowed_prefixes.as_ref().is_some_and(Vec::is_empty) {
                return Err(
                    "`allowed_prefixes` must not be empty: leave it out to allow every path".to_owned()
                );
            }
        }
        require_unique("key name", self.keys.iter().map(|key| &key.name))?;
        require_unique("key sha256", self.keys.iter().map(|key| &key.sha256))?;
        require_unique("route prefix", self.routes.iter().map(|route| &route.prefix))
    }
}

pub fn load(path: &Path) -> Result<Config, String> {
    let text =
        fs::read_to_string(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    parse(&text).map_err(|message| format!("invalid config {}: {message}", path.display()))
}

fn parse(text: &str) -> Result<Config, String> {
    let config: Config = toml::from_str(text).map_err(|error| describe(&error, text))?;
    config.validate()?;
    Ok(config)
}

/// TOML errors quote values and unknown names, and either may be a key pasted by mistake.
/// Only the line number, known field names and our own rules are safe to show.
fn describe(error: &toml::de::Error, text: &str) -> String {
    let problem = safe_problem(error.message());
    if is_missing_section(error.message()) {
        return problem;
    }
    let Some(start) = error.span().map(|span| span.start) else {
        return problem;
    };
    let line_number = text.bytes().take(start).filter(|byte| *byte == b'\n').count() + 1;
    match known_field_on(text.lines().nth(line_number - 1).unwrap_or_default()) {
        Some(field @ ("keys" | "routes")) if problem.ends_with(" a list") => {
            format!("line {line_number}, `{field}`: {problem} of `[[...]]` sections")
        }
        Some(field) => format!("line {line_number}, `{field}`: {problem}"),
        None => format!("line {line_number}: {problem}"),
    }
}

fn is_missing_section(message: &str) -> bool {
    REQUIRED_SECTIONS.iter().any(|section| message == format!("missing field `{section}`"))
}

fn known_field_on(line: &str) -> Option<&'static str> {
    let (name, _) = line.split_once('=')?;
    FIELDS.into_iter().find(|field| *field == name.trim())
}

fn safe_problem(message: &str) -> String {
    let names_a_known_field = message.starts_with("missing field `");
    if names_a_known_field || RULES.contains(&message) {
        return message.to_owned();
    }
    let kind = ["unknown field", "invalid type", "invalid value", "invalid length"]
        .into_iter()
        .find(|kind| message.starts_with(kind));
    // The expectation comes last and from our own types; everything before it may be quoted.
    match (kind, message.rsplit_once(", expected ")) {
        (Some(kind), Some((_, expected))) => format!("{kind}, expected {}", in_plain_words(expected)),
        (Some(kind), None) => kind.to_owned(),
        (None, _) => "invalid syntax or value".to_owned(),
    }
}

/// Serde describes expectations with Rust type names, which mean little to the config's author.
fn in_plain_words(expected: &str) -> &str {
    match expected {
        "a string" => "text in quotes",
        "a boolean" => "true or false",
        "a sequence" => "a list",
        "f64" => "a number",
        "u64" => "a whole number of at least 0",
        "a nonzero u64" => "a whole number of at least 1",
        "a nonzero u32" => "a whole number from 1 to 4294967295",
        _ if expected.starts_with("struct ") => "a section with named fields",
        known_field_names => known_field_names,
    }
}

fn is_printable_name(name: &str) -> bool {
    !name.is_empty() && !name.chars().any(char::is_control)
}

fn require_non_empty<T>(section: &str, entries: &[T]) -> Result<(), String> {
    if entries.is_empty() {
        return Err(format!("at least one entry is required in `{section}`"));
    }
    Ok(())
}

fn require_unique<T: Hash + Eq>(what: &str, values: impl Iterator<Item = T>) -> Result<(), String> {
    let mut seen = HashSet::new();
    for (index, value) in values.enumerate() {
        if !seen.insert(value) {
            return Err(format!("duplicate {what} in entry {}", index + 1));
        }
    }
    Ok(())
}

fn listen_address<'de, D: Deserializer<'de>>(deserializer: D) -> Result<SocketAddr, D::Error> {
    let text = String::deserialize(deserializer)?;
    text.parse().map_err(|_| D::Error::custom(LISTEN_RULE))
}

const fn enabled() -> bool {
    true
}

fn default_listen() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 8080))
}

const fn default_max_connections() -> NonZeroU32 {
    NonZeroU32::new(1024).expect("non-zero literal")
}

const fn default_max_body_bytes() -> u64 {
    1024 * 1024
}

const fn default_upstream_timeout_ms() -> NonZeroU64 {
    NonZeroU64::new(10_000).expect("non-zero literal")
}

const fn default_stream_idle_timeout_ms() -> NonZeroU64 {
    NonZeroU64::new(60_000).expect("non-zero literal")
}

const fn default_shutdown_timeout_ms() -> NonZeroU64 {
    NonZeroU64::new(10_000).expect("non-zero literal")
}
