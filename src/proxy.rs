//! The path of one request: identify, limit, route, forward.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use http_body_util::BodyExt;
use hyper::body::{Body, Incoming};
use hyper::header::{HeaderMap, LOCATION};
use hyper::{Method, Request, Response, StatusCode, Version};
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::client::legacy::{Client as HttpClient, Error as ForwardError};
use hyper_util::rt::{TokioExecutor, TokioTimer};
use tokio::time::timeout;

use crate::body::{DownloadBody, UploadBody, UploadStatus};
use crate::config::Config;
use crate::failed_keys::FailedKeys;
use crate::headers;
use crate::keys::{API_KEY_HEADER, Client, KeyRing};
use crate::log;
use crate::reply::{self, Rejection, ReplyBody};
use crate::routes::{self, Route};

const HEALTH_PATH: &str = "/healthz";

pub struct Gateway {
    keys: KeyRing,
    failed_keys: Option<FailedKeys>,
    health_check: bool,
    routes: Vec<Route>,
    max_body_bytes: u64,
    upstream_timeout: Duration,
    stream_idle_timeout: Duration,
    http: HttpClient<HttpConnector, UploadBody>,
}

impl Gateway {
    pub fn new(config: Config) -> Self {
        Self {
            max_body_bytes: config.max_body_bytes,
            upstream_timeout: config.upstream_timeout(),
            stream_idle_timeout: config.stream_idle_timeout(),
            keys: KeyRing::new(config.keys, config.rate_limit),
            failed_keys: config.failed_key_limit.map(FailedKeys::new),
            health_check: config.health_check,
            routes: config.routes,
            http: HttpClient::builder(TokioExecutor::new()).pool_timer(TokioTimer::new()).build_http(),
        }
    }

    pub async fn handle(&self, request: Request<Incoming>, peer: IpAddr) -> Response<ReplyBody> {
        let started = Instant::now();
        let method = request.method().clone();
        let uri = request.uri().clone();
        let caller = self.identify(request.headers(), peer);
        let client_name = caller.as_ref().ok().map(|client| client.name.as_str());

        let response = self.answer(request, caller, peer).await.unwrap_or_else(Rejection::into_response);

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
        request: Request<Incoming>,
        route: &Route,
        peer: IpAddr,
    ) -> Result<Response<ReplyBody>, Rejection> {
        let (head, body) = request.into_parts();
        let (body, upload) = UploadBody::new(body, self.max_body_bytes);
        let mut forwarded = Request::new(body);
        *forwarded.method_mut() = head.method;
        *forwarded.uri_mut() = route.upstream_uri(&head.uri).map_err(|_| Rejection::InvalidPath)?;
        *forwarded.headers_mut() = head.headers;
        headers::prepare_for_upstream(forwarded.headers_mut(), route.upstream(), peer)
            .map_err(|_| Rejection::UpstreamFailed)?;
        if has_unknown_length(forwarded.body()) {
            headers::mark_as_chunked(forwarded.headers_mut());
        }

        match timeout(self.upstream_timeout, self.http.request(forwarded)).await {
            Ok(Ok(response)) => match blame_client(upload.status()) {
                Some(rejection) => Err(rejection),
                None => self.relay(response, route),
            },
            Ok(Err(error)) => Err(blame_failure(upload.status(), route, &error)),
            Err(_) => Err(blame_timeout(upload.status())),
        }
    }

    fn relay(&self, response: Response<Incoming>, route: &Route) -> Result<Response<ReplyBody>, Rejection> {
        // `Upgrade` is never forwarded, so a protocol switch was not asked for.
        if response.status() == StatusCode::SWITCHING_PROTOCOLS {
            return Err(Rejection::UpstreamFailed);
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

fn blame_timeout(upload: UploadStatus) -> Rejection {
    match upload {
        UploadStatus::WaitingForClient => Rejection::ClientTooSlow,
        _ => Rejection::UpstreamTimedOut,
    }
}

/// The outer error only says "client error"; the cause is in its sources.
fn describe(error: &dyn std::error::Error) -> String {
    let causes = std::iter::successors(Some(error), |error| error.source());
    let messages: Vec<String> = causes.map(ToString::to_string).collect();
    messages.join(": ")
}
