//! The upstream servers of a route: whose turn it is, and who is left out for now.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use hyper::Uri;
use hyper::http::uri::{Authority, Scheme};
use serde::Deserialize;

#[cfg(test)]
mod tests;

pub const UPSTREAM_RULE: &str = "upstream must look like `http://host:port` or `https://host:port`, with a port from 1 to 65535 and no path or credentials";

/// How long an unreachable target is left out before it gets another chance.
const EXCLUSION: Duration = Duration::from_secs(10);

#[derive(Debug, Deserialize)]
#[serde(try_from = "String")]
pub struct Upstream {
    scheme: Scheme,
    authority: Authority,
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
        is_plain.then(|| Self { scheme: scheme.clone(), authority: authority.clone() })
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

#[derive(Debug)]
pub struct Target {
    upstream: Upstream,
    excluded_until: Mutex<Option<Instant>>,
}

impl Target {
    fn new(upstream: Upstream) -> Self {
        Self { upstream, excluded_until: Mutex::default() }
    }

    pub fn scheme(&self) -> &Scheme {
        &self.upstream.scheme
    }

    pub fn authority(&self) -> &Authority {
        &self.upstream.authority
    }

    pub fn exclude(&self, now: Instant) {
        *self.excluded_until() = Some(now + EXCLUSION);
    }

    fn is_excluded(&self, now: Instant) -> bool {
        self.excluded_until().is_some_and(|until| now < until)
    }

    fn excluded_until(&self) -> MutexGuard<'_, Option<Instant>> {
        self.excluded_until.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Debug)]
pub struct Targets {
    targets: Vec<Target>,
    turn: AtomicUsize,
}

impl Targets {
    pub fn new(upstreams: Vec<Upstream>) -> Self {
        let targets = upstreams.into_iter().map(Target::new).collect();
        Self { targets, turn: AtomicUsize::new(0) }
    }

    pub fn use_https(&self) -> bool {
        self.targets.iter().any(|target| *target.scheme() == Scheme::HTTPS)
    }

    /// Every target once, starting with the one whose turn it is. Excluded targets come last:
    /// trying them is still better than refusing the request.
    pub fn in_order_of_preference(&self, now: Instant) -> Vec<&Target> {
        let turn = self.turn.fetch_add(1, Ordering::Relaxed) % self.targets.len();
        let (later, sooner) = self.targets.split_at(turn);
        let in_turn = sooner.iter().chain(later);
        let (excluded, mut preferred): (Vec<_>, Vec<_>) = in_turn.partition(|target| target.is_excluded(now));
        preferred.extend(excluded);
        preferred
    }
}
