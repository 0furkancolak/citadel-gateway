//! Size and time limits, and how a route may differ from the rest of the gateway.

use std::num::NonZeroU64;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_body_bytes: u64,
    /// Longest wait from forwarding a request until the upstream sends response headers.
    pub upstream_timeout: Duration,
    /// Longest silence allowed inside a streamed response.
    pub stream_idle_timeout: Duration,
}

impl Limits {
    /// Longest time a client connection may move no byte. Every legitimate silence ends sooner:
    /// the upstream timeout bounds the wait for a response, the idle timeout each gap in it.
    pub fn client_stall_limit(&self) -> Duration {
        self.upstream_timeout.saturating_add(self.stream_idle_timeout)
    }
}

/// What a route sets itself.
#[derive(Debug, Default)]
pub struct LimitOverrides {
    pub max_body_bytes: Option<u64>,
    pub upstream_timeout_ms: Option<NonZeroU64>,
    pub stream_idle_timeout_ms: Option<NonZeroU64>,
}

impl LimitOverrides {
    pub fn or(&self, defaults: Limits) -> Limits {
        Limits {
            max_body_bytes: self.max_body_bytes.unwrap_or(defaults.max_body_bytes),
            upstream_timeout: self.upstream_timeout_ms.map_or(defaults.upstream_timeout, milliseconds),
            stream_idle_timeout: self
                .stream_idle_timeout_ms
                .map_or(defaults.stream_idle_timeout, milliseconds),
        }
    }
}

pub fn milliseconds(count: NonZeroU64) -> Duration {
    Duration::from_millis(count.get())
}
