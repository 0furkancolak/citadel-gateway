//! `check` and `routes`: explain a config without serving anything.

use std::path::Path;
use std::time::SystemTime;

use crate::config::{self, Config, KeyConfig};
use crate::peer::Protocol;
use crate::quota::Ledger;
use crate::routes::{Destination, Route};
use crate::targets::{Target, Targets};
use crate::tls::{self, TlsFiles};

/// Goes as far as a start would, but listens on nothing and writes nothing.
pub fn check(path: &Path) -> Result<String, String> {
    let config = config::load(path)?;
    config.tls.as_ref().map(TlsFiles::load).transpose()?;
    if config.routes.iter().filter_map(Route::targets).any(Targets::use_https) {
        tls::client_config(config.upstream_ca.as_deref())?;
    }
    config.usage_file.as_deref().map(Ledger::open).transpose()?;

    let mut lines = vec![
        format!("{} is valid", path.display()),
        format!("  listens on {}://{}", config.protocol().name(), config.listen),
    ];
    if let Some(address) = config.metrics_listen {
        lines.push(format!("  metrics on http://{address}/metrics"));
    }
    lines.push(format!("  {} keys, {} routes", config.keys.len(), config.routes.len()));
    lines.extend(warnings(&config).iter().map(|warning| format!("warning: {warning}")));
    Ok(lines.join("\n"))
}

fn warnings(config: &Config) -> Vec<String> {
    let mut warnings = Vec::new();
    if config.protocol() == Protocol::Http && !config.listen.ip().is_loopback() {
        warnings.push("reachable from the network, and API keys travel without TLS".to_owned());
    }
    if config.failed_key_limit.is_none() && !config.listen.ip().is_loopback() {
        warnings.push("wrong keys can be tried without limit: consider `failed_key_limit`".to_owned());
    }
    warnings.extend(config.keys.iter().flat_map(|key| warnings_about_key(key, &config.routes)));
    let in_maintenance = config.routes.iter().filter(|route| route.maintenance);
    warnings.extend(in_maintenance.map(|route| format!("route {} is under maintenance", route.name())));
    warnings
}

fn warnings_about_key(key: &KeyConfig, routes: &[Route]) -> Vec<String> {
    let mut warnings = Vec::new();
    if key.has_expired(SystemTime::now()) {
        warnings.push(format!("key {:?} has expired", key.name));
    }
    for prefix in key.allowed_prefixes.iter().flatten() {
        if !routes.iter().any(|route| route.shares_paths_with(prefix)) {
            warnings.push(format!("key {:?} may use {prefix}, but no route serves it", key.name));
        }
    }
    warnings
}

pub fn routes(path: &Path) -> Result<String, String> {
    let config = config::load(path)?;
    let mut routes: Vec<&Route> = config.routes.iter().collect();
    // The order in which they are considered, so the first line that fits is the answer.
    routes.sort_by_key(|route| std::cmp::Reverse(route.precedence()));
    let names: Vec<String> = routes.iter().map(|route| route.name().to_string()).collect();
    let width = names.iter().map(|name| name.chars().count()).max().unwrap_or_default();
    let lines =
        routes.iter().zip(&names).map(|(route, name)| format!("{name:width$}  -> {}", describe(route)));
    Ok(lines.collect::<Vec<String>>().join("\n"))
}

fn describe(route: &Route) -> String {
    let mut parts = vec![match &route.destination {
        Destination::Upstream(targets) => describe_targets(targets),
        Destination::Reply(reply) => format!("fixed reply {}", reply.status.as_u16()),
    }];
    let settings = [
        (route.maintenance, "under maintenance"),
        (route.strips_prefix(), "without the prefix"),
        (route.cache, "cached"),
        (route.websocket, "WebSocket"),
        (route.cors.is_some(), "CORS"),
        (route.bucket.is_some(), "own rate limit"),
        (route.retries > 0, "retries"),
    ];
    parts.extend(settings.into_iter().filter(|(is_on, _)| *is_on).map(|(_, name)| name.to_owned()));
    parts.join(", ")
}

fn describe_targets(targets: &Targets) -> String {
    let texts: Vec<String> = targets.iter().map(|target| describe_target(target)).collect();
    texts.join(" | ")
}

fn describe_target(target: &Target) -> String {
    let url = format!("{}://{}", target.scheme(), target.authority());
    match target.weight() {
        1 => url,
        weight => format!("{url} (weight {weight})"),
    }
}
