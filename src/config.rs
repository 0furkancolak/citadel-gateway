//! Reads the TOML config and rejects anything the gateway could not honour.

use std::collections::HashSet;
use std::fs;
use std::hash::Hash;
use std::net::SocketAddr;
use std::num::{NonZeroU32, NonZeroU64};
use std::path::Path;
use std::time::Duration;

use serde::Deserialize;

use crate::keys::KeyHash;
use crate::rate_limit::RateLimit;
use crate::routes::Route;

#[cfg(test)]
mod tests;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_listen")]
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
    pub keys: Vec<KeyConfig>,
    pub routes: Vec<Route>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyConfig {
    pub name: String,
    pub sha256: KeyHash,
    /// Replaces the global limit for this key.
    pub rate_limit: Option<RateLimit>,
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

/// The default TOML error quotes the offending line, which may hold a key pasted by mistake.
fn describe(error: &toml::de::Error, text: &str) -> String {
    let message = error.message();
    let preceding = error.span().and_then(|span| text.get(..span.start));
    match preceding {
        Some(preceding) => format!("line {}: {message}", preceding.matches('\n').count() + 1),
        None => message.to_owned(),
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
