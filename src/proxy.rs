//! The path of one request: identify, limit, route, forward.

use std::sync::Arc;
use std::time::{Duration, Instant};

use hyper::body::{Body, Incoming};
use hyper::header::{HeaderMap, ORIGIN};
use hyper::{Method, Request, Response};

use crate::config::Config;
use crate::failed_keys::FailedKeys;
use crate::forward::Forwarding;
use crate::health::{HealthChecks, Probe};
use crate::hosts::HostName;
use crate::keys::{API_KEY_HEADER, Client, KeyRing};
use crate::limits::Limits;
use crate::log;
use crate::peer::Peer;
use crate::reply::{self, Rejection, ReplyBody};
use crate::routes::{self, Destination, Route};
use crate::upstream_client::{self, UpstreamClient};

const HEALTH_PATH: &str = "/healthz";

pub struct Gateway {
    pub client_stall_limit: Duration,
    pub shutdown_timeout: Duration,
    keys: KeyRing,
    failed_keys: Option<Arc<FailedKeys>>,
    health_check: bool,
    routes: Vec<Route>,
    limits: Limits,
    http: UpstreamClient,
    health_checks: HealthChecks,
}

impl Gateway {
    pub fn new(config: Config) -> Result<Self, String> {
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
        let keys = self.keys.succeeded_by(std::mem::take(&mut config.keys), config.rate_limit);
        let mut successor = Self { keys, ..Self::new(config)? };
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

    pub async fn handle(&self, request: Request<Incoming>, peer: Peer) -> Response<ReplyBody> {
        let started = Instant::now();
        let method = request.method().clone();
        let uri = request.uri().clone();
        let caller = self.identify(request.headers(), peer);
        let client_name = caller.as_ref().ok().map(|client| client.name.as_str());

        let origin = request.headers().get(ORIGIN).cloned();
        let route = self.route_for(&request);
        let cors = route.ok().and_then(|route| route.cors.as_ref());

        let answer = match cors.and_then(|policy| policy.answer_preflight(&request)) {
            Some(preflight) => Ok(preflight),
            None => self.answer(request, route, caller, peer).await,
        };
        let mut response = answer.unwrap_or_else(Rejection::into_response);
        if let Some(policy) = cors {
            policy.apply(origin.as_ref(), response.headers_mut());
        }

        log::access(&log::Access {
            client: client_name,
            method: &method,
            path: uri.path(),
            status: response.status(),
            elapsed: started.elapsed(),
        });
        response
    }

    fn identify(&self, headers: &HeaderMap, peer: Peer) -> Result<&Client, Rejection> {
        if !headers.contains_key(API_KEY_HEADER) {
            return Err(Rejection::Unauthorized);
        }
        let now = Instant::now();
        if let Some(failed_keys) = &self.failed_keys {
            failed_keys
                .check(peer.address, now)
                .map_err(|retry_after| Rejection::RateLimited { retry_after })?;
        }
        self.keys.identify(headers).ok_or_else(|| {
            if let Some(failed_keys) = &self.failed_keys {
                failed_keys.record(peer.address, now);
            }
            Rejection::Unauthorized
        })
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
        peer: Peer,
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
        self.serve(request, route, peer).await
    }

    async fn serve(
        &self,
        request: Request<Incoming>,
        route: &Route,
        peer: Peer,
    ) -> Result<Response<ReplyBody>, Rejection> {
        if route.maintenance {
            return Err(Rejection::Maintenance);
        }
        let limits = route.limits.or(self.limits);
        if request.body().size_hint().lower() > limits.max_body_bytes {
            return Err(Rejection::BodyTooLarge);
        }
        let mut response = match &route.destination {
            Destination::Reply(reply) => reply.to_response(),
            Destination::Upstream(targets) => {
                Forwarding { http: &self.http, route, targets, limits, peer }.run(request).await?
            }
        };
        route.response_headers.apply(response.headers_mut());
        Ok(response)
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
