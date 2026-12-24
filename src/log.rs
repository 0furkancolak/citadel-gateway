//! Line based logging. API keys, header values and query strings never reach this module.

use std::io::Write;
use std::time::Duration;

use hyper::{Method, StatusCode};

pub struct Access<'a> {
    pub client: Option<&'a str>,
    pub method: &'a Method,
    pub path: &'a str,
    pub status: StatusCode,
    pub elapsed: Duration,
}

pub fn access(entry: &Access) {
    info(&format!(
        "{} {} {} client={} {}ms",
        entry.status.as_u16(),
        entry.method,
        entry.path,
        entry.client.unwrap_or("-"),
        entry.elapsed.as_millis(),
    ));
}

// A closed stdout or stderr must not take the gateway down, so write errors are ignored.
pub fn info(message: &str) {
    let _ = writeln!(std::io::stdout(), "{message}");
}

pub fn problem(message: &str) {
    let _ = writeln!(std::io::stderr(), "{message}");
}
