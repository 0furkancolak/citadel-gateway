//! Explains config mistakes without quoting the file, because any value may be a misplaced key.

use super::LISTEN_RULE;
use crate::addresses::NETWORK_RULE;
use crate::calendar::DATE_RULE;
use crate::cors::{CREDENTIALS_RULE, ORIGIN_RULE};
use crate::fixed_reply::REPLY_RULE;
use crate::header_rules::HEADER_RULE;
use crate::health::HEALTH_RULE;
use crate::hosts::HOST_RULE;
use crate::keys::HASH_RULE;
use crate::log::FORMAT_RULE;
use crate::metrics_server::METRICS_RULE;
use crate::quota::QUOTA_RULE;
use crate::rate_limit::RATE_RULE;
use crate::routes::{PREFIX_RULE, RETRY_RULE, TARGET_RULE};
use crate::targets::{UPSTREAM_ENTRY_RULE, UPSTREAM_RULE, WEIGHT_RULE};

/// Top-level sections without a default. A missing one has no line to point at.
const REQUIRED_SECTIONS: [&str; 3] = ["rate_limit", "keys", "routes"];

/// Our own explanations, which never quote the file.
const RULES: &[&str] = &[
    LISTEN_RULE,
    HASH_RULE,
    RATE_RULE,
    PREFIX_RULE,
    UPSTREAM_RULE,
    TARGET_RULE,
    ORIGIN_RULE,
    CREDENTIALS_RULE,
    HOST_RULE,
    HEADER_RULE,
    REPLY_RULE,
    UPSTREAM_ENTRY_RULE,
    WEIGHT_RULE,
    HEALTH_RULE,
    RETRY_RULE,
    NETWORK_RULE,
    DATE_RULE,
    QUOTA_RULE,
    FORMAT_RULE,
    METRICS_RULE,
];

const FIELDS: &[&str] = &[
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
    "tls",
    "certificate",
    "private_key",
    "upstream_ca",
    "watch_config",
    "host",
    "respond",
    "status",
    "body",
    "content_type",
    "maintenance",
    "url",
    "weight",
    "health_path",
    "health_interval_ms",
    "health_threshold",
    "circuit_breaker",
    "failures",
    "open_ms",
    "retries",
    "valid_until",
    "quota",
    "per_day",
    "per_month",
    "usage_file",
    "allowed_ips",
    "denied_ips",
    "trusted_proxies",
    "access_log",
    "metrics_listen",
    "cache",
    "cache_max_bytes",
    "request_headers",
    "response_headers",
    "set",
    "remove",
];

/// TOML errors quote values and unknown names, and either may be a key pasted by mistake.
/// Only the line number, known field names and our own rules are safe to show.
pub fn describe(error: &toml::de::Error, text: &str) -> String {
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
    FIELDS.iter().copied().find(|field| *field == name.trim())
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
        "a TOML datetime" => "a date such as 2030-12-31",
        "f64" => "a number",
        "u64" => "a whole number of at least 0",
        "a nonzero u64" => "a whole number of at least 1",
        "a nonzero u32" => "a whole number from 1 to 4294967295",
        _ if expected.starts_with("struct ") => "a section with named fields",
        known_field_names => known_field_names,
    }
}
