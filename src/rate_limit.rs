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

pub struct TokenBucket {
    tokens_per_second: f64,
    capacity: f64,
    level: Mutex<Level>,
}

struct Level {
    tokens: f64,
    updated: Instant,
}

impl TokenBucket {
    pub fn new(limit: RateLimit) -> Self {
        let capacity = f64::from(limit.burst.get());
        Self {
            tokens_per_second: limit.requests_per_second.0,
            capacity,
            level: Mutex::new(Level { tokens: capacity, updated: Instant::now() }),
        }
    }

    /// Like `take`, but leaves the token in place.
    pub fn check(&self, now: Instant) -> Result<(), Duration> {
        self.refilled(now).wait_for_token(self.tokens_per_second)
    }

    /// How much of the burst is available, from 0 to 1.
    pub fn fill_ratio(&self, now: Instant) -> f64 {
        self.refilled(now).tokens / self.capacity
    }

    /// Takes one token, or returns how long the caller has to wait for the next one.
    pub fn take(&self, now: Instant) -> Result<(), Duration> {
        let mut level = self.refilled(now);
        level.wait_for_token(self.tokens_per_second)?;
        level.tokens -= 1.0;
        Ok(())
    }

    fn refilled(&self, now: Instant) -> MutexGuard<'_, Level> {
        let mut level = self.level.lock().unwrap_or_else(PoisonError::into_inner);
        let elapsed = now.saturating_duration_since(level.updated).as_secs_f64();
        level.tokens = (level.tokens + elapsed * self.tokens_per_second).min(self.capacity);
        level.updated = level.updated.max(now);
        level
    }
}

impl Level {
    fn wait_for_token(&self, tokens_per_second: f64) -> Result<(), Duration> {
        if self.tokens < 1.0 {
            let missing = 1.0 - self.tokens;
            return Err(Duration::from_secs_f64(missing / tokens_per_second));
        }
        Ok(())
    }
}
