//! Line based logging. API keys, header values and query strings never reach this module.

use std::fmt::Write as _;
use std::io::Write as _;
use std::net::IpAddr;
use std::time::{Duration, SystemTime};

use hyper::{Method, StatusCode};
use serde::Deserialize;

use crate::calendar;

#[cfg(test)]
mod tests;

pub const FORMAT_RULE: &str = "access_log must be \"text\" or \"json\"";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub enum AccessLogFormat {
    #[default]
    Text,
    /// One JSON object per line, with more details than the text.
    Json,
}

impl TryFrom<String> for AccessLogFormat {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        match text.as_str() {
            "text" => Ok(Self::Text),
            "json" => Ok(Self::Json),
            _ => Err(FORMAT_RULE),
        }
    }
}

pub struct Access<'a> {
    pub request_id: &'a str,
    pub address: IpAddr,
    /// The name of the key.
    pub client: Option<&'a str>,
    pub method: &'a Method,
    pub route: Option<&'a str>,
    pub path: &'a str,
    pub status: StatusCode,
    pub elapsed: Duration,
}

pub fn access(entry: &Access, format: AccessLogFormat) {
    info(&match format {
        AccessLogFormat::Text => as_text(entry),
        AccessLogFormat::Json => as_json(entry, SystemTime::now()),
    });
}

fn as_text(entry: &Access) -> String {
    format!(
        "{} {} {} client={} {}ms",
        entry.status.as_u16(),
        entry.method,
        entry.path,
        entry.client.unwrap_or("-"),
        entry.elapsed.as_millis(),
    )
}

fn as_json(entry: &Access, now: SystemTime) -> String {
    format!(
        r#"{{"time":{},"request_id":{},"address":{},"client":{},"method":{},"route":{},"path":{},"status":{},"duration_ms":{}}}"#,
        json_text(&calendar::timestamp(now)),
        json_text(entry.request_id),
        json_text(&entry.address.to_string()),
        entry.client.map_or("null".to_owned(), json_text),
        json_text(entry.method.as_str()),
        entry.route.map_or("null".to_owned(), json_text),
        json_text(entry.path),
        entry.status.as_u16(),
        entry.elapsed.as_millis(),
    )
}

fn json_text(text: &str) -> String {
    let mut quoted = String::from("\"");
    for character in text.chars() {
        match character {
            '"' | '\\' => quoted.extend(['\\', character]),
            control if control.is_control() => {
                // Writing to a string cannot fail.
                let _ = write!(quoted, "\\u{:04x}", u32::from(control));
            }
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

// A closed stdout or stderr must not take the gateway down, so write errors are ignored.
pub fn info(message: &str) {
    let _ = writeln!(std::io::stdout(), "{message}");
}

pub fn problem(message: &str) {
    let _ = writeln!(std::io::stderr(), "{message}");
}
