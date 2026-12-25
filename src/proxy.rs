//! The path of one request: identify, limit, route, forward.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use hyper::body::{Body, Incoming};
use hyper::header::{HeaderMap, ORIGIN};
use hyper::{Method, Request, Response};

use crate::addresses::{AddressRules, Network};
use crate::cache::{CacheSlot, ResponseCache};
use crate::config::Config;
use crate::failed_keys::FailedKeys;
use crate::forward::Forwarding;
use crate::health::{HealthChecks, Probe};
use crate::hosts::HostName;
use crate::keys::{API_KEY_HEADER, Client, KeyRing};
use crate::limits::Limits;
use crate::log::{self, Access, AccessLogFormat};
use crate::metrics::{Metrics, TargetState};
use crate::peer::{Peer, Visitor};
use crate::quota::Ledger;
use crate::reply::{self, Rejection, ReplyBody};
use crate::request_id;
use crate::routes::{self, Destination, Route};
use crate::upstream_client::{self, UpstreamClient};

const HEALTH_PATH: &str = "/healthz";

pub struct Gateway {
    pub client_stall_limit: Duration,
    pub shutdown_timeout: Duration,
    keys: KeyRing,
    failed_keys: Option<Arc<FailedKeys>>,
    ledger: Option<Arc<Ledger>>,
    address_rules: AddressRules,
    trusted_proxies: Option<Vec<Network>>,
    access_log: AccessLogFormat,
    metrics: Arc<Metrics>,
    cache: Arc<ResponseCache>,
    health_check: bool,
    routes: Vec<Route>,
    limits: Limits,
    http: UpstreamClient,
    health_checks: HealthChecks,
}

impl Gateway {
    pub fn new(config: Config) -> Result<Self, String> {
        let ledger = config.usage_file.as_deref().map(Ledger::open).transpose()?;
        Self::with_ledger(config, ledger.map(Arc::new))
    }

    fn with_ledger(config: Config, ledger: Option<Arc<Ledger>>) -> Result<Self, String> {
        if let Some(ledger) = &ledger {
            // Better to fail now than to notice later that nothing was counted.
            ledger.try_save()?;
        }
        let defaults = config.limits();
        let of_routes = config.routes.iter().map(|route| route.limits.or(defaults));
        let all_limits: Vec<Limits> = of_routes.chain([defaults]).collect();
        let shortest_timeout =
            all_limits.iter().map(|limits| limits.upstream_timeout).min().unwrap_or_default();
        let http = upstream_client::build(&config.routes, config.upstream_ca.as_deref(), shortest_timeout)?;
        Ok(Self {
            http,
            client_stall_limit: all_limits.iter().map(Limits::client_stall_limit).max().unwrap_or_default(),
            shutdown_timeout: config.shutdown_timeout(),
            limits: defaults,
            keys: KeyRing::new(config.keys, config.rate_limit),
            failed_keys: config.failed_key_limit.map(|limit| Arc::new(FailedKeys::new(limit))),
            ledger,
            address_rules: AddressRules { allowed: config.allowed_ips, denied: config.denied_ips },
            trusted_proxies: config.trusted_proxies,
            access_log: config.access_log,
            metrics: Arc::default(),
            cache: Arc::new(ResponseCache::new(config.cache_max_bytes)),
            health_check: config.health_check,
            routes: config.routes,
            health_checks: HealthChecks::default(),
        })
    }

    /// Separate from `new`, because a successor first takes over the targets it already knows.
    pub fn with_health_checks(mut self) -> Self {
        for route in &self.routes {
            let Some(targets) = route.targets() else {
                continue;
            };
            let Some(check) = &targets.policy().health_check else {
                continue;
            };
            for target in targets.iter() {
                self.health_checks.start(Probe {
                    check: check.clone(),
                    target: target.clone(),
                    route_name: route.name().to_string(),
                    request_headers: route.request_headers.clone(),
                    http: self.http.clone(),
                });
            }
        }
        self
    }

    /// A gateway for a changed config that remembers who used how much of which limit.
    pub fn succeeded_by(&self, mut config: Config) -> Result<Self, String> {
        let ledger = self.ledger_for(config.usage_file.as_deref())?;
        let keys = self.keys.succeeded_by(std::mem::take(&mut config.keys), config.rate_limit);
        let metrics = self.metrics.clone();
        let mut successor = Self { keys, metrics, ..Self::with_ledger(config, ledger)? };
        if let (Some(old), Some(new)) = (&self.failed_keys, &mut successor.failed_keys) {
            old.change_limit(new.limit(), Instant::now());
            *new = old.clone();
        }
        for route in &mut successor.routes {
            if let Some(old) = self.routes.iter().find(|old| old.name() == route.name()) {
                route.keep_state_of(old, Instant::now());
            }
        }
        Ok(successor.with_health_checks())
    }

    fn ledger_for(&self, path: Option<&Path>) -> Result<Option<Arc<Ledger>>, String> {
        let known = self.ledger.as_ref().filter(|ledger| Some(ledger.path()) == path);
        match known {
            Some(ledger) => Ok(Some(ledger.clone())),
            None => Ok(path.map(Ledger::open).transpose()?.map(Arc::new)),
        }
    }

    pub fn counts_usage(&self) -> bool {
        self.ledger.is_some()
    }

    /// Writes the used quotas to the disk, which may block.
    pub fn save_usage(&self) {
        if let Some(ledger) = &self.ledger {
            ledger.save();
        }
    }

    pub fn metrics_text(&self) -> String {
        let now = Instant::now();
        let states = self.routes.iter().filter_map(|route| Some((route, route.targets()?))).flat_map(
            |(route, targets)| {
                targets.iter().map(move |target| TargetState {
                    route: route.name().to_string(),
                    target: target.authority().to_string(),
                    works: targets.works(target, now),
                })
            },
        );
        self.metrics.to_text(&states.collect::<Vec<_>>())
    }

    pub async fn handle(&self, mut request: Request<Incoming>, peer: Peer) -> Response<ReplyBody> {
        let started = Instant::now();
        let method = request.method().clone();
        let uri = request.uri().clone();
        let request_id = request_id::for_request(request.headers());
        request_id::attach(&request_id, request.headers_mut());
        let visitor = Visitor::new(peer, request.headers(), self.trusted_proxies.as_deref());
        let caller = self.identify(request.headers(), &visitor);
        let client_name = caller.as_ref().ok().map(|client| client.name.as_str());

        let origin = request.headers().get(ORIGIN).cloned();
        let route = self.route_for(&request);
        let cors = route.ok().and_then(|route| route.cors.as_ref());
        // Strangers must not fill the statistics of a route by guessing its path.
        let route_name = route.ok().filter(|_| client_name.is_some()).map(|route| route.name().to_string());

        let is_admitted = self.address_rules.admit(visitor.client);
        let answer = match cors.and_then(|policy| policy.answer_preflight(&request)) {
            _ if !is_admitted => Err(Rejection::AddressRefused),
            Some(preflight) => Ok(preflight),
            None => self.answer(request, route, caller, &visitor).await,
        };
        let mut response = answer.unwrap_or_else(Rejection::into_response);
        if let Some(policy) = cors {
            policy.apply(origin.as_ref(), response.headers_mut());
        }
        request_id::attach(&request_id, response.headers_mut());

        let elapsed = started.elapsed();
        self.metrics.record(route_name.as_deref(), client_name, response.status(), elapsed);
        let entry = Access {
            request_id: &request_id,
            address: visitor.client,
            client: client_name,
            method: &method,
            route: route_name.as_deref(),
            path: uri.path(),
            status: response.status(),
            elapsed,
        };
        log::access(&entry, self.access_log);
        response
    }

    fn identify(&self, headers: &HeaderMap, visitor: &Visitor) -> Result<&Client, Rejection> {
        if !headers.contains_key(API_KEY_HEADER) {
            return Err(Rejection::Unauthorized);
        }
        let now = Instant::now();
        if let Some(failed_keys) = &self.failed_keys {
            failed_keys
                .check(visitor.client, now)
                .map_err(|retry_after| Rejection::RateLimited { retry_after })?;
        }
        let client = self.keys.identify(headers).ok_or_else(|| {
            if let Some(failed_keys) = &self.failed_keys {
                failed_keys.record(visitor.client, now);
            }
            Rejection::Unauthorized
        })?;
        if client.is_expired(SystemTime::now()) { Err(Rejection::KeyExpired) } else { Ok(client) }
    }

    /// Requests with a key are left alone, because a route may cover the same path.
    fn is_health_check(&self, request: &Request<Incoming>) -> bool {
        self.health_check
            && request.uri().path() == HEALTH_PATH
            && matches!(*request.method(), Method::GET | Method::HEAD)
            && !request.headers().contains_key(API_KEY_HEADER)
    }

    async fn answer(
        &self,
        request: Request<Incoming>,
        route: Result<&Route, Rejection>,
        caller: Result<&Client, Rejection>,
        visitor: &Visitor,
    ) -> Result<Response<ReplyBody>, Rejection> {
        if self.is_health_check(&request) {
            return Ok(reply::healthy());
        }
        let client = caller?;
        let now = Instant::now();
        client.bucket.take(now).map_err(|retry_after| Rejection::RateLimited { retry_after })?;
        if !client.may_access(request.uri().path()) {
            return Err(Rejection::Forbidden);
        }
        let route = route?;
        if let Some(bucket) = &route.bucket {
            bucket.take(now).map_err(|retry_after| Rejection::RateLimited { retry_after })?;
        }
        self.count_against_quota(client)?;
        self.serve(request, route, client, visitor).await
    }

    fn count_against_quota(&self, client: &Client) -> Result<(), Rejection> {
        let (Some(ledger), Some(quota)) = (&self.ledger, &client.quota) else {
            return Ok(());
        };
        ledger
            .count(&client.name, quota, SystemTime::now())
            .map_err(|retry_after| Rejection::QuotaUsedUp { retry_after })
    }

    async fn serve(
        &self,
        request: Request<Incoming>,
        route: &Route,
        client: &Client,
        visitor: &Visitor,
    ) -> Result<Response<ReplyBody>, Rejection> {
        if route.maintenance {
            return Err(Rejection::Maintenance);
        }
        let limits = route.limits.or(self.limits);
        if request.body().size_hint().lower() > limits.max_body_bytes {
            return Err(Rejection::BodyTooLarge);
        }
        match &route.destination {
            Destination::Reply(reply) => {
                let mut response = reply.to_response();
                route.response_headers.apply(response.headers_mut());
                Ok(response)
            }
            Destination::Upstream(targets) => {
                let forwarding = Forwarding { http: &self.http, route, targets, limits, visitor };
                self.fetch(request, client, &forwarding).await
            }
        }
    }

    /// Gets the answer from the cache or from the upstream.
    async fn fetch(
        &self,
        request: Request<Incoming>,
        client: &Client,
        forwarding: &Forwarding<'_>,
    ) -> Result<Response<ReplyBody>, Rejection> {
        let route = forwarding.route;
        let route_name = route.name().to_string();
        let has_body = !request.body().is_end_stream();
        let (head, body) = request.into_parts();
        let slot =
            if route.cache && !has_body { self.cache.slot(&client.name, &route_name, &head) } else { None };
        if let Some(response) = slot.as_ref().and_then(CacheSlot::stored_response) {
            return Ok(response);
        }
        let changes_something = !head.method.is_safe();
        let path = head.uri.path().to_owned();
        let mut response = forwarding.run(head, body).await?;
        route.response_headers.apply(response.headers_mut());
        if route.cache && changes_something {
            self.cache.invalidate(&route_name, &path);
        }
        Ok(match slot {
            Some(slot) => slot.keep(response),
            None => response,
        })
    }

    fn route_for(&self, request: &Request<Incoming>) -> Result<&Route, Rejection> {
        let path = request.uri().path();
        if routes::has_dot_segment(path) {
            return Err(Rejection::InvalidPath);
        }
        let host = HostName::requested_by(request.uri(), request.headers());
        routes::find(&self.routes, host.as_ref(), path).ok_or(Rejection::NoRoute)
    }
}
