//! Asks upstream targets regularly whether they are well.

use std::num::{NonZeroU32, NonZeroU64};
use std::sync::Arc;
use std::time::Duration;

use hyper::header::{HeaderValue, USER_AGENT};
use hyper::http::uri::PathAndQuery;
use hyper::{Request, Uri};
use tokio::task::AbortHandle;
use tokio::time::{MissedTickBehavior, interval, timeout};

use crate::body::UploadBody;
use crate::header_rules::HeaderRules;
use crate::limits::milliseconds;
use crate::log;
use crate::targets::Target;
use crate::upstream_client::UpstreamClient;

pub const HEALTH_RULE: &str =
    "`health_path` must start with `/`, and `health_interval_ms` and `health_threshold` need it";

const AGENT: HeaderValue = HeaderValue::from_static("citadel-gateway-health-check");
const DEFAULT_INTERVAL: Duration = Duration::from_secs(10);
const DEFAULT_THRESHOLD: NonZeroU32 = NonZeroU32::new(3).expect("non-zero literal");

#[derive(Debug, Clone)]
pub struct HealthCheck {
    path: PathAndQuery,
    interval: Duration,
    /// Failed checks in a row before a target counts as unhealthy.
    threshold: NonZeroU32,
}

impl HealthCheck {
    pub fn new(
        path: Option<String>,
        interval_ms: Option<NonZeroU64>,
        threshold: Option<NonZeroU32>,
    ) -> Result<Option<Self>, &'static str> {
        let Some(path) = path else {
            let is_unused = interval_ms.is_none() && threshold.is_none();
            return if is_unused { Ok(None) } else { Err(HEALTH_RULE) };
        };
        let path = path.parse().ok().filter(|_| path.starts_with('/')).ok_or(HEALTH_RULE)?;
        let interval = interval_ms.map_or(DEFAULT_INTERVAL, milliseconds);
        Ok(Some(Self { path, interval, threshold: threshold.unwrap_or(DEFAULT_THRESHOLD) }))
    }
}

/// Running checks. They end when this is dropped.
#[derive(Default)]
pub struct HealthChecks(Vec<AbortHandle>);

impl Drop for HealthChecks {
    fn drop(&mut self) {
        self.0.iter().for_each(AbortHandle::abort);
    }
}

impl HealthChecks {
    pub fn start(&mut self, probe: Probe) {
        self.0.push(tokio::spawn(probe.run()).abort_handle());
    }
}

/// The repeated check of one target.
pub struct Probe {
    pub check: HealthCheck,
    pub target: Arc<Target>,
    pub route_name: String,
    pub request_headers: HeaderRules,
    pub http: UpstreamClient,
}

impl Probe {
    async fn run(self) {
        let mut ticks = interval(self.check.interval);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut failures_in_a_row = 0;
        loop {
            ticks.tick().await;
            if self.succeeds().await {
                failures_in_a_row = 0;
                self.report(Health::Good);
            } else {
                failures_in_a_row += 1;
                if failures_in_a_row >= self.check.threshold.get() {
                    self.report(Health::Bad);
                }
            }
        }
    }

    async fn succeeds(&self) -> bool {
        let Some(request) = self.request() else {
            return false;
        };
        let answer = timeout(self.check.interval, self.http.request(request)).await;
        matches!(answer, Ok(Ok(response)) if response.status().is_success())
    }

    fn request(&self) -> Option<Request<UploadBody>> {
        let uri = Uri::builder()
            .scheme(self.target.scheme().clone())
            .authority(self.target.authority().clone())
            .path_and_query(self.check.path.clone())
            .build()
            .ok()?;
        let mut request = Request::new(UploadBody::empty());
        *request.uri_mut() = uri;
        request.headers_mut().insert(USER_AGENT, AGENT);
        self.request_headers.apply(request.headers_mut());
        Some(request)
    }

    fn report(&self, health: Health) {
        if self.target.set_health(health) == health {
            return;
        }
        let (target, route) = (self.target.authority(), &self.route_name);
        match health {
            Health::Good => log::info(&format!("target {target} of route {route} is healthy again")),
            Health::Bad => log::problem(&format!("target {target} of route {route} is unhealthy")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Good,
    Bad,
}
