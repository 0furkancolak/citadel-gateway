//! Sends an accepted request to one of its route's targets and passes the answer back.

use std::error::Error;
use std::io;
use std::time::Instant;

use http_body_util::BodyExt;
use hyper::body::{Body, Incoming};
use hyper::header::LOCATION;
use hyper::http::request::Parts;
use hyper::upgrade::OnUpgrade;
use hyper::{Request, Response, StatusCode, Version};
use hyper_util::client::legacy::Error as ForwardError;
use tokio::time::timeout_at;

use crate::body::{DownloadBody, Upload, UploadBody, UploadStatus};
use crate::headers;
use crate::limits::Limits;
use crate::log;
use crate::peer::Peer;
use crate::reply::{Rejection, ReplyBody};
use crate::routes::Route;
use crate::targets::{Target, Targets};
use crate::upstream_client::UpstreamClient;
use crate::websocket;

/// Everything about a request's way to the upstream that its route has decided.
pub struct Forwarding<'a> {
    pub http: &'a UpstreamClient,
    pub route: &'a Route,
    pub targets: &'a Targets,
    pub limits: Limits,
    pub peer: Peer,
}

impl Forwarding<'_> {
    pub async fn run(&self, mut request: Request<Incoming>) -> Result<Response<ReplyBody>, Rejection> {
        let upgrade = if self.route.websocket { websocket::requested_upgrade(&mut request) } else { None };
        let (head, body) = request.into_parts();
        let upload = Upload::new(body, self.limits.max_body_bytes);
        let deadline = tokio::time::Instant::now() + self.limits.upstream_timeout;
        let mut failure = Rejection::UpstreamFailed;
        for target in self.targets.in_order_of_preference(Instant::now()) {
            let Some(body) = upload.take_unread() else {
                break;
            };
            let mut request = self.upstream_request(&head, body, target)?;
            if upgrade.is_some() {
                websocket::announce_upgrade(request.headers_mut());
            }
            match timeout_at(deadline, self.http.request(request)).await {
                Ok(Ok(response)) => {
                    return match blame_client(upload.status()) {
                        Some(rejection) => Err(rejection),
                        None => self.relay(response, upgrade),
                    };
                }
                // Without a connection nothing was sent, so another target may get the request.
                Ok(Err(error)) if error.is_connect() => {
                    target.exclude(Instant::now());
                    failure = report_unreachable(self.route, target, &error);
                }
                Ok(Err(error)) => return Err(blame_failure(upload.status(), self.route, &error)),
                Err(_) => return Err(blame_timeout(upload.status())),
            }
        }
        Err(failure)
    }

    fn upstream_request(
        &self,
        head: &Parts,
        body: UploadBody,
        target: &Target,
    ) -> Result<Request<UploadBody>, Rejection> {
        let mut request = Request::new(body);
        *request.method_mut() = head.method.clone();
        *request.uri_mut() =
            self.route.upstream_uri(&head.uri, target).map_err(|_| Rejection::InvalidPath)?;
        *request.headers_mut() = head.headers.clone();
        headers::prepare_for_upstream(request.headers_mut(), target.authority(), self.peer)
            .map_err(|_| Rejection::UpstreamFailed)?;
        self.route.request_headers.apply(request.headers_mut());
        if has_unknown_length(request.body()) {
            headers::mark_as_chunked(request.headers_mut());
        }
        Ok(request)
    }

    fn relay(
        &self,
        response: Response<Incoming>,
        upgrade: Option<OnUpgrade>,
    ) -> Result<Response<ReplyBody>, Rejection> {
        if response.status() == StatusCode::SWITCHING_PROTOCOLS {
            return upgrade
                .and_then(|client| websocket::accept_upgrade(client, response))
                .ok_or(Rejection::UpstreamFailed);
        }
        let idle_timeout = self.limits.stream_idle_timeout;
        let route_name = self.route.name().to_string();
        let mut response =
            response.map(|body| DownloadBody::new(body, idle_timeout, route_name).boxed_unsync());
        *response.version_mut() = Version::HTTP_11;
        headers::remove_hop_by_hop(response.headers_mut());
        let location = response.headers().get(LOCATION);
        if let Some(location) = location.and_then(|location| self.route.client_location(location)) {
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
        log::problem(&format!("upstream failed on route {}: {}", route.name(), describe(error)));
        Rejection::UpstreamFailed
    })
}

fn report_unreachable(route: &Route, target: &Target, error: &ForwardError) -> Rejection {
    let (address, prefix) = (target.authority(), route.name());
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
