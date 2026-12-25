//! Token bucket: `burst` requests at once, refilled at a steady rate.

use std::num::NonZeroU32;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Deserialize;

#[cfg(test)]
mod tests;

/// Slower rates would make the wait time meaningless and overflow `Duration`.
const MIN_REQUESTS_PER_SECOND: f64 = 0.001;
pub const RATE_RULE: &str = "requests_per_second must be at least 0.001";

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RateLimit {
    requests_per_second: RequestsPerSecond,
    burst: NonZeroU32,
}

impl RateLimit {
    fn capacity(self) -> f64 {
        f64::from(self.burst.get())
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(try_from = "f64")]
struct RequestsPerSecond(f64);

impl TryFrom<f64> for RequestsPerSecond {
    type Error = &'static str;

    fn try_from(rate: f64) -> Result<Self, Self::Error> {
        if rate.is_finite() && rate >= MIN_REQUESTS_PER_SECOND { Ok(Self(rate)) } else { Err(RATE_RULE) }
    }
}

#[cfg(test)]
impl RateLimit {
    pub fn for_tests(requests_per_second: f64, burst: u32) -> Self {
        Self {
            requests_per_second: RequestsPerSecond(requests_per_second),
            burst: NonZeroU32::new(burst).unwrap(),
        }
    }
}

#[derive(Debug)]
pub struct TokenBucket {
    level: Mutex<Level>,
}

#[derive(Debug)]
struct Level {
    limit: RateLimit,
    tokens: f64,
    updated: Instant,
}

impl TokenBucket {
    pub fn new(limit: RateLimit) -> Self {
        let level = Level { limit, tokens: limit.capacity(), updated: Instant::now() };
        Self { level: Mutex::new(level) }
    }

    pub fn limit(&self) -> RateLimit {
        self.level.lock().unwrap_or_else(PoisonError::into_inner).limit
    }

    /// Keeps the tokens that are left, so a changed limit does not forgive past requests.
    pub fn change_limit(&self, limit: RateLimit, now: Instant) {
        let mut level = self.refilled(now);
        level.limit = limit;
        level.tokens = level.tokens.min(limit.capacity());
    }

    /// Like `take`, but leaves the token in place.
    pub fn check(&self, now: Instant) -> Result<(), Duration> {
        self.refilled(now).wait_for_token()
    }

    /// How much of the burst is available, from 0 to 1.
    pub fn fill_ratio(&self, now: Instant) -> f64 {
        let level = self.refilled(now);
        level.tokens / level.limit.capacity()
    }

    /// Takes one token, or returns how long the caller has to wait for the next one.
    pub fn take(&self, now: Instant) -> Result<(), Duration> {
        let mut level = self.refilled(now);
        level.wait_for_token()?;
        level.tokens -= 1.0;
        Ok(())
    }

    fn refilled(&self, now: Instant) -> MutexGuard<'_, Level> {
        let mut level = self.level.lock().unwrap_or_else(PoisonError::into_inner);
        let elapsed = now.saturating_duration_since(level.updated).as_secs_f64();
        let refilled = level.tokens + elapsed * level.limit.requests_per_second.0;
        level.tokens = refilled.min(level.limit.capacity());
        level.updated = level.updated.max(now);
        level
    }
}

impl Level {
    fn wait_for_token(&self) -> Result<(), Duration> {
        if self.tokens < 1.0 {
            let missing = 1.0 - self.tokens;
            return Err(Duration::from_secs_f64(missing / self.limit.requests_per_second.0));
        }
        Ok(())
    }
}
