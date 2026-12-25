//! Turns two readings of the counters into rates.

use std::collections::BTreeMap;
use std::time::Instant;

use super::samples::{self, Sample};
use crate::metrics::{DURATION, REQUESTS, TARGET_UP};

#[cfg(test)]
mod tests;

/// The counters at one moment.
#[derive(Default)]
pub struct Snapshot {
    routes: BTreeMap<String, Counts>,
    keys: BTreeMap<String, Counts>,
    pub targets: Vec<TargetLine>,
}

pub struct TargetLine {
    pub route: String,
    pub target: String,
    pub works: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Counts {
    requests: f64,
    client_errors: f64,
    server_errors: f64,
    timed_requests: f64,
    seconds: f64,
}

impl Snapshot {
    pub fn read(text: &str) -> Self {
        let mut snapshot = Self::default();
        for sample in samples::read_all(text) {
            snapshot.add(&sample);
        }
        snapshot
    }

    fn add(&mut self, sample: &Sample) {
        let route = sample.label("route").to_owned();
        if sample.name == REQUESTS {
            let status = sample.label("status");
            self.routes.entry(route).or_default().add_requests(status, sample.value);
            self.keys.entry(sample.label("key").to_owned()).or_default().add_requests(status, sample.value);
        } else if sample.name == TARGET_UP {
            let target = sample.label("target").to_owned();
            self.targets.push(TargetLine { route, target, works: sample.value > 0.0 });
        } else if let Some(kind) = sample.name.strip_prefix(DURATION) {
            match kind {
                "_sum" => self.routes.entry(route).or_default().seconds = sample.value,
                "_count" => self.routes.entry(route).or_default().timed_requests = sample.value,
                _ => {}
            }
        }
    }
}

impl Counts {
    fn add_requests(&mut self, status: &str, count: f64) {
        self.requests += count;
        match status {
            "4xx" => self.client_errors += count,
            "5xx" => self.server_errors += count,
            _ => {}
        }
    }

    /// What was added since `earlier`. Counters that went down belong to a restarted gateway.
    fn since(self, earlier: Self) -> Self {
        if self.requests < earlier.requests {
            return self;
        }
        Self {
            requests: self.requests - earlier.requests,
            client_errors: self.client_errors - earlier.client_errors,
            server_errors: self.server_errors - earlier.server_errors,
            timed_requests: self.timed_requests - earlier.timed_requests,
            seconds: self.seconds - earlier.seconds,
        }
    }
}

/// The latest reading and what happened since the one before.
#[derive(Default)]
pub struct Traffic {
    latest: Snapshot,
    read_at: Option<Instant>,
    pub routes: Vec<Line>,
    pub keys: Vec<Line>,
}

#[derive(Debug, PartialEq)]
pub struct Line {
    pub name: String,
    pub requests_per_second: f64,
    pub total_requests: f64,
    pub client_errors_per_second: f64,
    pub server_errors_per_second: f64,
    /// Over the requests since the last reading, if there were any.
    pub mean_milliseconds: Option<f64>,
}

impl Traffic {
    pub fn update(&mut self, snapshot: Snapshot, now: Instant) {
        let elapsed =
            self.read_at.map(|before| (now - before).as_secs_f64()).filter(|seconds| *seconds > 0.0);
        self.routes = lines(&self.latest.routes, &snapshot.routes, elapsed);
        self.keys = lines(&self.latest.keys, &snapshot.keys, elapsed);
        self.latest = snapshot;
        self.read_at = Some(now);
    }

    pub fn targets(&self) -> &[TargetLine] {
        &self.latest.targets
    }

    pub fn requests_per_second(&self) -> f64 {
        self.routes.iter().map(|line| line.requests_per_second).sum()
    }
}

/// Without an earlier reading there are totals but no rates yet.
fn lines(
    earlier: &BTreeMap<String, Counts>,
    latest: &BTreeMap<String, Counts>,
    elapsed: Option<f64>,
) -> Vec<Line> {
    let mut lines: Vec<Line> = latest
        .iter()
        .map(|(name, counts)| {
            let added = counts.since(earlier.get(name).copied().unwrap_or_default());
            let per_second = |count: f64| elapsed.map_or(0.0, |seconds| count / seconds);
            let has_timing = elapsed.is_some() && added.timed_requests > 0.0;
            Line {
                name: name.clone(),
                requests_per_second: per_second(added.requests),
                total_requests: counts.requests,
                client_errors_per_second: per_second(added.client_errors),
                server_errors_per_second: per_second(added.server_errors),
                mean_milliseconds: has_timing.then_some(added.seconds / added.timed_requests * 1000.0),
            }
        })
        .collect();
    lines.sort_by(|left, right| right.requests_per_second.total_cmp(&left.requests_per_second));
    lines
}
