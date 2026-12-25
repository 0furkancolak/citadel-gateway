//! Reads the TOML config and rejects anything the gateway could not honour.

use std::collections::HashSet;
use std::fs;
use std::hash::Hash;
use std::net::SocketAddr;
use std::num::{NonZeroU32, NonZeroU64};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::de::{Deserialize, Deserializer, Error};

use crate::addresses::Network;
use crate::calendar::Date;
use crate::keys::KeyHash;
use crate::limits::{Limits, milliseconds};
use crate::log::AccessLogFormat;
use crate::metrics_server;
use crate::peer::Protocol;
use crate::quota::Quota;
use crate::rate_limit::RateLimit;
use crate::routes::{PathPrefix, Route};
use crate::tls::TlsFiles;

mod errors;
#[cfg(test)]
mod tests;

const LISTEN_RULE: &str = "listen must be an IP address and port, such as 127.0.0.1:8080";

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_listen", deserialize_with = "listen_address")]
    pub listen: SocketAddr,
    /// Serves HTTPS instead of HTTP.
    pub tls: Option<TlsFiles>,
    /// Further root certificates to trust when an upstream uses HTTPS.
    pub upstream_ca: Option<PathBuf>,
    /// Rereads the config whenever its file changes, as if SIGHUP had been sent.
    #[serde(default)]
    pub watch_config: bool,
    #[serde(default = "default_max_connections")]
    max_connections: NonZeroU32,
    #[serde(default = "default_max_body_bytes")]
    max_body_bytes: u64,
    /// Shared by all routes that use the cache.
    #[serde(default = "default_cache_max_bytes")]
    pub cache_max_bytes: u64,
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
    /// Where the requests of keys with a quota are counted.
    pub usage_file: Option<PathBuf>,
    /// Without this list every address may connect.
    pub allowed_ips: Option<Vec<Network>>,
    #[serde(default)]
    pub denied_ips: Vec<Network>,
    /// Proxies in front of the gateway, whose `X-Forwarded-For` is believed.
    pub trusted_proxies: Option<Vec<Network>>,
    #[serde(default)]
    pub access_log: AccessLogFormat,
    /// Serves `/metrics` on an address of its own.
    #[serde(default, deserialize_with = "metrics_server::local_address")]
    pub metrics_listen: Option<SocketAddr>,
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
    /// The last day, in UTC, on which the key works.
    pub valid_until: Option<Date>,
    /// Needs `usage_file`.
    pub quota: Option<Quota>,
}

impl KeyConfig {
    pub fn has_expired(&self, now: SystemTime) -> bool {
        self.valid_until.is_some_and(|last_day| last_day.has_passed(now))
    }
}

impl Config {
    pub fn max_connections(&self) -> u32 {
        self.max_connections.get()
    }

    pub fn protocol(&self) -> Protocol {
        if self.tls.is_some() { Protocol::Https } else { Protocol::Http }
    }

    /// What applies wherever a route does not say otherwise.
    pub fn limits(&self) -> Limits {
        Limits {
            max_body_bytes: self.max_body_bytes,
            upstream_timeout: milliseconds(self.upstream_timeout_ms),
            stream_idle_timeout: milliseconds(self.stream_idle_timeout_ms),
        }
    }

    /// Longest wait for running requests after a termination signal.
    pub fn shutdown_timeout(&self) -> Duration {
        milliseconds(self.shutdown_timeout_ms)
    }

    /// Files named in the config are found next to it, wherever the gateway is started.
    fn resolve_paths(&mut self, config_directory: &Path) {
        let tls_files = self.tls.iter_mut().flat_map(TlsFiles::paths_mut);
        for path in tls_files.chain(&mut self.upstream_ca).chain(&mut self.usage_file) {
            *path = config_directory.join(&*path);
        }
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
        if self.allowed_ips.as_ref().is_some_and(Vec::is_empty) {
            return Err("`allowed_ips` must not be empty: leave it out to allow every address".to_owned());
        }
        if self.usage_file.is_none() && self.keys.iter().any(|key| key.quota.is_some()) {
            return Err("`quota` needs a `usage_file` to count in".to_owned());
        }
        require_unique("key name", self.keys.iter().map(|key| &key.name))?;
        require_unique("key sha256", self.keys.iter().map(|key| &key.sha256))?;
        require_unique("route prefix", self.routes.iter().map(Route::name))
    }
}

pub fn load(path: &Path) -> Result<Config, String> {
    let text =
        fs::read_to_string(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let mut config =
        parse(&text).map_err(|message| format!("invalid config {}: {message}", path.display()))?;
    config.resolve_paths(path.parent().unwrap_or(Path::new("")));
    Ok(config)
}

fn parse(text: &str) -> Result<Config, String> {
    let config: Config = toml::from_str(text).map_err(|error| errors::describe(&error, text))?;
    config.validate()?;
    Ok(config)
}

pub fn is_printable_name(name: &str) -> bool {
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

const fn default_cache_max_bytes() -> u64 {
    16 * 1024 * 1024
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
