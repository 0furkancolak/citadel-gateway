//! Counts requests and writes the counts in the Prometheus text format.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use hyper::StatusCode;

#[cfg(test)]
mod tests;

pub const REQUESTS: &str = "citadel_gateway_requests_total";
pub const DURATION: &str = "citadel_gateway_request_duration_seconds";
pub const TARGET_UP: &str = "citadel_gateway_target_up";

/// Stands for a request without a valid key, or one that no route covers.
pub const NOBODY: &str = "-";

const DURATION_LIMITS_MS: [u64; 11] = [5, 10, 25, 50, 100, 250, 500, 1_000, 2_500, 5_000, 10_000];

#[derive(Default)]
pub struct Metrics(Mutex<Counters>);

#[derive(Default)]
struct Counters {
    requests: BTreeMap<RequestLabels, u64>,
    durations: BTreeMap<String, Histogram>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct RequestLabels {
    route: String,
    key: String,
    /// The first digit of the status code.
    status_class: u16,
}

#[derive(Default)]
struct Histogram {
    /// How many requests took no longer than each limit.
    within_limit: [u64; DURATION_LIMITS_MS.len()],
    count: u64,
    total: Duration,
}

impl Histogram {
    fn add(&mut self, elapsed: Duration) {
        for (count, limit) in self.within_limit.iter_mut().zip(DURATION_LIMITS_MS) {
            *count += u64::from(elapsed <= Duration::from_millis(limit));
        }
        self.count += 1;
        self.total = self.total.saturating_add(elapsed);
    }
}

pub struct TargetState {
    pub route: String,
    pub target: String,
    pub works: bool,
}

impl Metrics {
    pub fn record(&self, route: Option<&str>, key: Option<&str>, status: StatusCode, elapsed: Duration) {
        let route = route.unwrap_or(NOBODY).to_owned();
        let labels = RequestLabels {
            route: route.clone(),
            key: key.unwrap_or(NOBODY).to_owned(),
            status_class: status.as_u16() / 100,
        };
        let mut counters = self.counters();
        *counters.requests.entry(labels).or_default() += 1;
        counters.durations.entry(route).or_default().add(elapsed);
    }

    pub fn to_text(&self, targets: &[TargetState]) -> String {
        let mut text = String::new();
        // Writing to a string cannot fail.
        let _ = self.write(&mut text, targets);
        text
    }

    fn write(&self, text: &mut String, targets: &[TargetState]) -> fmt::Result {
        let counters = self.counters();
        writeln!(text, "# HELP {REQUESTS} Answered requests.\n# TYPE {REQUESTS} counter")?;
        for (RequestLabels { route, key, status_class }, count) in &counters.requests {
            let (route, key) = (label(route), label(key));
            writeln!(text, "{REQUESTS}{{route={route},key={key},status=\"{status_class}xx\"}} {count}")?;
        }
        writeln!(text, "# HELP {DURATION} Time until the response headers were ready.")?;
        writeln!(text, "# TYPE {DURATION} histogram")?;
        for (route, histogram) in &counters.durations {
            write_histogram(text, &label(route), histogram)?;
        }
        writeln!(text, "# HELP {TARGET_UP} Whether a target is in regular use.\n# TYPE {TARGET_UP} gauge")?;
        for TargetState { route, target, works } in targets {
            let (route, target) = (label(route), label(target));
            writeln!(text, "{TARGET_UP}{{route={route},target={target}}} {}", u8::from(*works))?;
        }
        Ok(())
    }

    fn counters(&self) -> MutexGuard<'_, Counters> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn write_histogram(text: &mut String, route: &str, histogram: &Histogram) -> fmt::Result {
    let Histogram { within_limit, count, total } = histogram;
    for (limit, within) in DURATION_LIMITS_MS.into_iter().zip(within_limit) {
        let limit = Duration::from_millis(limit).as_secs_f64();
        writeln!(text, "{DURATION}_bucket{{route={route},le=\"{limit}\"}} {within}")?;
    }
    writeln!(text, "{DURATION}_bucket{{route={route},le=\"+Inf\"}} {count}")?;
    writeln!(text, "{DURATION}_sum{{route={route}}} {}", total.as_secs_f64())?;
    writeln!(text, "{DURATION}_count{{route={route}}} {count}")
}

fn label(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', r"\\").replace('"', "\\\"").replace('\n', r"\n"))
}
