//! The upstream servers of a route: whose turn it is, and who is left out for now.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use hyper::Uri;
use hyper::http::uri::{Authority, Scheme};
use serde::Deserialize;

use crate::breaker::{Circuit, CircuitBreaker, Outcome};
use crate::health::{Health, HealthCheck};

#[cfg(test)]
mod tests;

pub const UPSTREAM_RULE: &str = "upstream must look like `http://host:port` or `https://host:port`, with a port from 1 to 65535 and no path or credentials";

pub const UPSTREAM_ENTRY_RULE: &str =
    "an upstream is either text in quotes or `{ url = \"http://host:port\", weight = 1 }`";
pub const WEIGHT_RULE: &str = "weight must be a whole number from 1 to 100";

const WEIGHTS: std::ops::RangeInclusive<u32> = 1..=100;

/// How long an unreachable target is left out before it gets another chance.
const EXCLUSION: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "UpstreamConfig")]
pub struct Upstream {
    scheme: Scheme,
    authority: Authority,
    /// Its share of the requests compared with the other targets of the route.
    weight: u32,
}

#[derive(Deserialize)]
#[serde(
    untagged,
    expecting = "an upstream is either text in quotes or `{ url = \"http://host:port\", weight = 1 }`"
)]
enum UpstreamConfig {
    Url(String),
    Weighted(WeightedConfig),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WeightedConfig {
    url: String,
    weight: u32,
}

impl TryFrom<UpstreamConfig> for Upstream {
    type Error = &'static str;

    fn try_from(config: UpstreamConfig) -> Result<Self, Self::Error> {
        match config {
            UpstreamConfig::Url(url) => url.try_into(),
            UpstreamConfig::Weighted(WeightedConfig { url, weight }) if WEIGHTS.contains(&weight) => {
                Ok(Self { weight, ..url.try_into()? })
            }
            UpstreamConfig::Weighted(_) => Err(WEIGHT_RULE),
        }
    }
}

impl TryFrom<String> for Upstream {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse::<Uri>().ok().and_then(Self::from_uri).ok_or(UPSTREAM_RULE)
    }
}

impl Upstream {
    fn from_uri(uri: Uri) -> Option<Self> {
        let is_plain = uri.path() == "/" && uri.query().is_none();
        let scheme = uri.scheme().filter(|scheme| [Scheme::HTTP, Scheme::HTTPS].contains(scheme))?;
        let authority = uri.authority().filter(|authority| is_usable_authority(authority))?;
        is_plain.then(|| Self { scheme: scheme.clone(), authority: authority.clone(), weight: 1 })
    }
}

/// `Authority` accepts ports that do not fit and then reports none, which would silently mean 80.
fn is_usable_authority(authority: &Authority) -> bool {
    let host = authority.host();
    let port_is_usable = match authority.as_str().strip_prefix(host) {
        Some("") => true,
        Some(port) => is_usable_port(port.trim_start_matches(':')),
        None => false,
    };
    !host.is_empty() && !authority.as_str().contains('@') && port_is_usable
}

fn is_usable_port(text: &str) -> bool {
    text.bytes().all(|byte| byte.is_ascii_digit()) && text.parse::<u16>().is_ok_and(|port| port != 0)
}

/// One upstream server and what is known about its condition.
#[derive(Debug)]
pub struct Target {
    upstream: Upstream,
    condition: Mutex<Condition>,
}

#[derive(Debug)]
struct Condition {
    excluded_until: Option<Instant>,
    health: Health,
    circuit: Circuit,
}

impl Target {
    fn new(upstream: Upstream) -> Self {
        let condition = Condition { excluded_until: None, health: Health::Good, circuit: Circuit::default() };
        Self { upstream, condition: Mutex::new(condition) }
    }

    pub fn scheme(&self) -> &Scheme {
        &self.upstream.scheme
    }

    pub fn authority(&self) -> &Authority {
        &self.upstream.authority
    }

    pub fn weight(&self) -> u32 {
        self.upstream.weight
    }

    pub fn exclude(&self, now: Instant) {
        self.condition().excluded_until = Some(now + EXCLUSION);
    }

    /// Returns the previous health.
    pub fn set_health(&self, health: Health) -> Health {
        std::mem::replace(&mut self.condition().health, health)
    }

    fn condition(&self) -> MutexGuard<'_, Condition> {
        self.condition.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// How a route treats targets that do not work.
#[derive(Debug, Default)]
pub struct FailurePolicy {
    pub health_check: Option<HealthCheck>,
    pub circuit_breaker: Option<CircuitBreaker>,
}

#[derive(Debug)]
pub struct Targets {
    targets: Vec<Arc<Target>>,
    policy: FailurePolicy,
    /// Positions in `targets`, each as often as its weight says and evenly mixed.
    schedule: Vec<usize>,
    turn: AtomicUsize,
}

impl Targets {
    pub fn new(upstreams: Vec<Upstream>, policy: FailurePolicy) -> Self {
        let weights: Vec<u32> = upstreams.iter().map(|upstream| upstream.weight).collect();
        let targets = upstreams.into_iter().map(|upstream| Arc::new(Target::new(upstream))).collect();
        Self { targets, policy, schedule: mixed_schedule(&weights), turn: AtomicUsize::new(0) }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Arc<Target>> {
        self.targets.iter()
    }

    pub fn policy(&self) -> &FailurePolicy {
        &self.policy
    }

    pub fn use_https(&self) -> bool {
        self.targets.iter().any(|target| *target.scheme() == Scheme::HTTPS)
    }

    /// Carries on with what is known about targets that both configs name.
    pub fn keep_state_of(&mut self, old: &Self) {
        for target in &mut self.targets {
            if let Some(known) = old.targets.iter().find(|known| known.upstream == target.upstream) {
                *target = known.clone();
            }
        }
    }

    /// Every target once, starting with the one whose turn it is. Targets in a bad condition come
    /// last: trying them is still better than refusing the request.
    pub fn in_order_of_preference(&self, now: Instant) -> Vec<&Target> {
        let turn = self.turn.fetch_add(1, Ordering::Relaxed) % self.schedule.len();
        let (later, sooner) = self.schedule.split_at(turn);
        let mut in_turn = Vec::with_capacity(self.targets.len());
        for position in sooner.iter().chain(later) {
            if !in_turn.contains(position) {
                in_turn.push(*position);
            }
        }
        let (mut preferred, others): (Vec<_>, Vec<_>) = in_turn
            .into_iter()
            .map(|position| &*self.targets[position])
            .partition(|target| self.works(target, now));
        preferred.extend(others);
        preferred
    }

    pub fn works(&self, target: &Target, now: Instant) -> bool {
        let condition = target.condition();
        let is_excluded = condition.excluded_until.is_some_and(|until| now < until);
        // Without a check nobody would ever call the target healthy again.
        let is_unhealthy = self.policy.health_check.is_some() && condition.health == Health::Bad;
        let circuit_is_open = self.policy.circuit_breaker.is_some() && condition.circuit.is_open(now);
        !is_excluded && !is_unhealthy && !circuit_is_open
    }

    /// Fails with the remaining time while the circuit of the target is open.
    pub fn admit(&self, target: &Target, now: Instant) -> Result<(), Duration> {
        match &self.policy.circuit_breaker {
            Some(breaker) => breaker.admit(&mut target.condition().circuit, now),
            None => Ok(()),
        }
    }

    pub fn record(&self, target: &Target, outcome: Outcome, now: Instant) {
        if let Some(breaker) = &self.policy.circuit_breaker {
            breaker.record(&mut target.condition().circuit, outcome, now);
        }
    }
}

/// Smooth weighted round robin: every step each target gains its weight, and the one that is
/// furthest ahead gets the turn and pays for a whole round. Weights 3 and 1 give `0010`.
fn mixed_schedule(weights: &[u32]) -> Vec<usize> {
    let round: i64 = weights.iter().map(|weight| i64::from(*weight)).sum();
    let mut credits = vec![0; weights.len()];
    (0..round)
        .map(|_| {
            for (credit, weight) in credits.iter_mut().zip(weights) {
                *credit += i64::from(*weight);
            }
            let chosen = position_of_first_maximum(&credits);
            credits[chosen] -= round;
            chosen
        })
        .collect()
}

fn position_of_first_maximum(values: &[i64]) -> usize {
    let maximum = values.iter().max();
    values.iter().position(|value| Some(value) == maximum).unwrap_or_default()
}
