//! Circuit breaker: stops sending requests to a target that keeps failing.

use std::num::{NonZeroU32, NonZeroU64};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::limits::milliseconds;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CircuitBreaker {
    /// Failures in a row that open the circuit.
    failures: NonZeroU32,
    /// How long it stays open before a single request may try again.
    open_ms: NonZeroU64,
}

#[derive(Debug, Default)]
pub struct Circuit {
    failures_in_a_row: u32,
    open_until: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Failure,
}

impl CircuitBreaker {
    /// Lets a request pass, or returns how long the circuit stays open.
    ///
    /// The request that passes after that time is a trial. It keeps the circuit open for the
    /// others by itself, so a trial that is never finished cannot block the target forever.
    pub fn admit(&self, circuit: &mut Circuit, now: Instant) -> Result<(), Duration> {
        let Some(open_until) = circuit.open_until else {
            return Ok(());
        };
        if now < open_until {
            return Err(open_until - now);
        }
        circuit.open_until = Some(now + self.open_time());
        Ok(())
    }

    pub fn record(&self, circuit: &mut Circuit, outcome: Outcome, now: Instant) {
        if outcome == Outcome::Success {
            *circuit = Circuit::default();
            return;
        }
        circuit.failures_in_a_row = circuit.failures_in_a_row.saturating_add(1);
        if circuit.failures_in_a_row >= self.failures.get() {
            circuit.open_until = Some(now + self.open_time());
        }
    }

    fn open_time(&self) -> Duration {
        milliseconds(self.open_ms)
    }
}

impl Circuit {
    pub fn is_open(&self, now: Instant) -> bool {
        self.open_until.is_some_and(|until| now < until)
    }
}
