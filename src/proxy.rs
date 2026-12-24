//! The path of one request: identify, limit, route, forward.

use std::error::Error;
use std::io;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use http_body_util::BodyExt;
use hyper::body::{Body, Incoming};
use hyper::header::{HeaderMap, LOCATION, ORIGIN};
use hyper::http::request::Parts;
use hyper::upgrade::OnUpgrade;
use hyper::{Method, Request, Response, StatusCode, Version};
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::client::legacy::{Client as HttpClient, Error as ForwardError};
use hyper_util::rt::{TokioExecutor, TokioTimer};
use tokio::time::timeout_at;

use crate::body::{DownloadBody, Upload, UploadBody, UploadStatus};
use crate::config::Config;
use crate::failed_keys::FailedKeys;
use crate::headers;
use crate::keys::{API_KEY_HEADER, Client, KeyRing};
use crate::log;
use crate::reply::{self, Rejection, ReplyBody};
use crate::routes::{self, Route};
use crate::targets::Target;
use crate::websocket;

const HEALTH_PATH: &str = "/healthz";
const MAX_CONNECT_TIME: Duration = Duration::from_secs(3);

pub struct Gateway {
    pub client_stall_limit: Duration,
    pub shutdown_timeout: Duration,
    keys: KeyRing,
    failed_keys: Option<Arc<FailedKeys>>,
    health_check: bool,
    routes: Vec<Route>,
    max_body_bytes: u64,
    upstream_timeout: Duration,
    stream_idle_timeout: Duration,
    http: HttpClient<HttpConnector, UploadBody>,
}

fn http_client(upstream_timeout: Duration) -> HttpClient<HttpConnector, UploadBody> {
    let mut connector = HttpConnector::new();
    // Leaves time for another target when one does not even refuse the connection.
    connector.set_connect_timeout(Some(MAX_CONNECT_TIME.min(upstream_timeout / 2)));
    HttpClient::builder(TokioExecutor::new()).pool_timer(TokioTimer::new()).build(connector)
}

impl Gateway {
    pub fn new(config: Config) -> Self {
        Self {
            http: http_client(config.upstream_timeout()),
            client_stall_limit: config.client_stall_limit(),
            shutdown_timeout: config.shutdown_timeout(),
            max_body_bytes: config.max_body_bytes,
            upstream_timeout: config.upstream_timeout(),
            stream_idle_timeout: config.stream_idle_timeout(),
            keys: KeyRing::new(config.keys, config.rate_limit),
            failed_keys: config.failed_key_limit.map(|limit| Arc::new(FailedKeys::new(limit))),
            health_check: config.health_check,
            routes: config.routes,
        }
    }

    /// A gateway for a changed config that remembers who used how much of which limit.
    pub fn succeeded_by(&self, mut config: Config) -> Self {
        let keys = self.keys.succeeded_by(std::mem::take(&mut config.keys), config.rate_limit);
        let mut successor = Self { keys, ..Self::new(config) };
        if let (Some(old), Some(new)) = (&self.failed_keys, &mut successor.failed_keys) {
            old.change_limit(new.limit(), Instant::now());
            *new = old.clone();
        }
        successor
    }

    pub async fn handle(&self, request: Request<Incoming>, peer: IpAddr) -> Response<ReplyBody> {
        let started = Instant::now();
        let method = request.method().clone();
        let uri = request.uri().clone();
        let caller = self.identify(request.headers(), peer);
        let client_name = caller.as_ref().ok().map(|client| client.name.as_str());

        let origin = request.headers().get(ORIGIN).cloned();
        let cors = self.route_for(uri.path()).ok().and_then(|route| route.cors.as_ref());

        let answer = match cors.and_then(|policy| policy.answer_preflight(&request)) {
            Some(preflight) => Ok(preflight),
            None => self.answer(request, caller, peer).await,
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

    fn identify(&self, headers: &HeaderMap, peer: IpAddr) -> Result<&Client, Rejection> {
        if !headers.contains_key(API_KEY_HEADER) {
            return Err(Rejection::Unauthorized);
        }
        let now = Instant::now();
        if let Some(failed_keys) = &self.failed_keys {
            failed_keys.check(peer, now).map_err(|retry_after| Rejection::RateLimited { retry_after })?;
        }
        self.keys.identify(headers).ok_or_else(|| {
            if let Some(failed_keys) = &self.failed_keys {
                failed_keys.record(peer, now);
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
        caller: Result<&Client, Rejection>,
        peer: IpAddr,
    ) -> Result<Response<ReplyBody>, Rejection> {
        if self.is_health_check(&request) {
            return Ok(reply::healthy());
        }
        let client = caller?;
        client.bucket.take(Instant::now()).map_err(|retry_after| Rejection::RateLimited { retry_after })?;
        if !client.may_access(request.uri().path()) {
            return Err(Rejection::Forbidden);
        }
        let route = self.route_for(request.uri().path())?;
        if request.body().size_hint().lower() > self.max_body_bytes {
            return Err(Rejection::BodyTooLarge);
        }
        self.forward(request, route, peer).await
    }

    fn route_for(&self, path: &str) -> Result<&Route, Rejection> {
        if routes::has_dot_segment(path) {
            return Err(Rejection::InvalidPath);
        }
        routes::find(&self.routes, path).ok_or(Rejection::NoRoute)
    }

    async fn forward(
        &self,
        mut request: Request<Incoming>,
        route: &Route,
        peer: IpAddr,
    ) -> Result<Response<ReplyBody>, Rejection> {
        let upgrade = if route.websocket { websocket::requested_upgrade(&mut request) } else { None };
        let (head, body) = request.into_parts();
        let upload = Upload::new(body, self.max_body_bytes);
        let deadline = tokio::time::Instant::now() + self.upstream_timeout;
        let mut failure = Rejection::UpstreamFailed;
        for target in route.targets.in_order_of_preference(Instant::now()) {
            let Some(body) = upload.take_unread() else {
                break;
            };
            let mut request = upstream_request(&head, body, route, target, peer)?;
            if upgrade.is_some() {
                websocket::announce_upgrade(request.headers_mut());
            }
            match timeout_at(deadline, self.http.request(request)).await {
                Ok(Ok(response)) => {
                    return match blame_client(upload.status()) {
                        Some(rejection) => Err(rejection),
                        None => self.relay(response, route, upgrade),
                    };
                }
                // Without a connection nothing was sent, so another target may get the request.
                Ok(Err(error)) if error.is_connect() => {
                    target.exclude(Instant::now());
                    failure = report_unreachable(route, target, &error);
                }
                Ok(Err(error)) => return Err(blame_failure(upload.status(), route, &error)),
                Err(_) => return Err(blame_timeout(upload.status())),
            }
        }
        Err(failure)
    }

    fn relay(
        &self,
        response: Response<Incoming>,
        route: &Route,
        upgrade: Option<OnUpgrade>,
    ) -> Result<Response<ReplyBody>, Rejection> {
        if response.status() == StatusCode::SWITCHING_PROTOCOLS {
            return upgrade
                .and_then(|client| websocket::accept_upgrade(client, response))
                .ok_or(Rejection::UpstreamFailed);
        }
        let idle_timeout = self.stream_idle_timeout;
        let mut response = response
            .map(|body| DownloadBody::new(body, idle_timeout, route.prefix.to_string()).boxed_unsync());
        *response.version_mut() = Version::HTTP_11;
        headers::remove_hop_by_hop(response.headers_mut());
        let location = response.headers().get(LOCATION);
        if let Some(location) = location.and_then(|location| route.client_location(location)) {
            response.headers_mut().insert(LOCATION, location);
        }
        Ok(response)
    }
}

fn upstream_request(
    head: &Parts,
    body: UploadBody,
    route: &Route,
    target: &Target,
    peer: IpAddr,
) -> Result<Request<UploadBody>, Rejection> {
    let mut request = Request::new(body);
    *request.method_mut() = head.method.clone();
    *request.uri_mut() = route.upstream_uri(&head.uri, target).map_err(|_| Rejection::InvalidPath)?;
    *request.headers_mut() = head.headers.clone();
    headers::prepare_for_upstream(request.headers_mut(), target.authority(), peer)
        .map_err(|_| Rejection::UpstreamFailed)?;
    if has_unknown_length(request.body()) {
        headers::mark_as_chunked(request.headers_mut());
    }
    Ok(request)
}

fn has_unknown_length(body: &impl Body) -> bool {
    !body.is_end_stream() && body.size_hint().exact().is_none()
}

/// A broken upload wins over whatever the upstream made of the partial request.
fn blame_client(upload: UploadStatus) -> Option<Rejection> {
    match upload {
        UploadStatus::TooLarge => Some(Rejection::BodyTooLarge),
        UploadStatus::ClientFailed => Some(Rejection::InvalidBody),
        UploadStatus::WaitingForClient | UploadStatus::WaitingForUpstream => None,
    }
}

fn blame_failure(upload: UploadStatus, route: &Route, error: &ForwardError) -> Rejection {
    blame_client(upload).unwrap_or_else(|| {
        log::problem(&format!("upstream failed on route {}: {}", route.prefix, describe(error)));
        Rejection::UpstreamFailed
    })
}

fn report_unreachable(route: &Route, target: &Target, error: &ForwardError) -> Rejection {
    let (address, prefix) = (target.authority(), &route.prefix);
    log::problem(&format!(
        "upstream failed on route {prefix}: target {address} is unreachable: {}",
        describe(error)
    ));
    if is_timeout(error) { Rejection::UpstreamTimedOut } else { Rejection::UpstreamFailed }
}

fn is_timeout(error: &(dyn Error + 'static)) -> bool {
    causes(error)
        .filter_map(|cause| cause.downcast_ref::<io::Error>())
        .any(|cause| cause.kind() == io::ErrorKind::TimedOut)
}

fn blame_timeout(upload: UploadStatus) -> Rejection {
    match upload {
        UploadStatus::WaitingForClient => Rejection::ClientTooSlow,
        _ => Rejection::UpstreamTimedOut,
    }
}

/// The outer error only says "client error"; the cause is in its sources.
fn describe(error: &(dyn Error + 'static)) -> String {
    let messages: Vec<String> = causes(error).map(ToString::to_string).collect();
    messages.join(": ")
}

fn causes<'a>(error: &'a (dyn Error + 'static)) -> impl Iterator<Item = &'a (dyn Error + 'static)> {
    std::iter::successors(Some(error), |error| (**error).source())
}
