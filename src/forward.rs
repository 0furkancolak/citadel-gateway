//! Sends an accepted request to one of its route's targets and passes the answer back.

use std::error::Error;
use std::io;
use std::time::{Duration, Instant};

use http_body_util::BodyExt;
use hyper::body::{Body, Incoming};
use hyper::header::LOCATION;
use hyper::http::request::Parts;
use hyper::upgrade::OnUpgrade;
use hyper::{Request, Response, StatusCode, Version};
use hyper_util::client::legacy::Error as ForwardError;
use tokio::time::{sleep, timeout_at};

use crate::body::{DownloadBody, Upload, UploadBody, UploadStatus};
use crate::breaker::Outcome;
use crate::headers;
use crate::limits::Limits;
use crate::log;
use crate::peer::Visitor;
use crate::reply::{Rejection, ReplyBody};
use crate::routes::Route;
use crate::targets::{Target, Targets};
use crate::upstream_client::UpstreamClient;
use crate::websocket;

const FIRST_RETRY_DELAY: Duration = Duration::from_millis(50);

/// Everything about a request's way to the upstream that its route has decided.
pub struct Forwarding<'a> {
    pub http: &'a UpstreamClient,
    pub route: &'a Route,
    pub targets: &'a Targets,
    pub limits: Limits,
    pub visitor: &'a Visitor,
}

/// One client request on its way through one or more attempts.
struct Journey {
    head: Parts,
    upgrade: Option<OnUpgrade>,
    upload: Upload,
    deadline: tokio::time::Instant,
}

impl Journey {
    /// Safe methods change nothing at the upstream (RFC 9110, section 9.2.1). A body could not be
    /// sent twice, because it is not kept.
    fn may_be_repeated(&self) -> bool {
        self.head.method.is_safe() && self.upgrade.is_none() && !self.upload.has_content()
    }
}

enum Attempt {
    Answered(Response<Incoming>),
    /// The target could not be reached, so it knows nothing about the request.
    NeverSent(Rejection),
    Failed {
        rejection: Rejection,
        repetition: Repetition,
    },
}

#[derive(PartialEq, Eq)]
enum Repetition {
    MayHelp,
    Useless,
}

impl Attempt {
    fn is_worth_repeating(&self) -> bool {
        match self {
            Self::Answered(response) => is_failure(response.status()),
            Self::NeverSent(_) => false,
            Self::Failed { repetition, .. } => *repetition == Repetition::MayHelp,
        }
    }
}

/// Answers that speak about the state of the upstream and not about the request.
fn is_failure(status: StatusCode) -> bool {
    matches!(status, StatusCode::BAD_GATEWAY | StatusCode::SERVICE_UNAVAILABLE | StatusCode::GATEWAY_TIMEOUT)
}

impl Forwarding<'_> {
    pub async fn run(&self, mut request: Request<Incoming>) -> Result<Response<ReplyBody>, Rejection> {
        let upgrade = if self.route.websocket { websocket::requested_upgrade(&mut request) } else { None };
        let (head, body) = request.into_parts();
        let upload = Upload::new(body, self.limits.max_body_bytes);
        let deadline = tokio::time::Instant::now() + self.limits.upstream_timeout;
        let journey = Journey { head, upgrade, upload, deadline };
        let mut failure = Rejection::UpstreamFailed;
        for target in self.targets.in_order_of_preference(Instant::now()) {
            if let Err(retry_after) = self.targets.admit(target, Instant::now()) {
                failure = Rejection::CircuitOpen { retry_after };
                continue;
            }
            let Some(body) = journey.upload.take_unread() else {
                break;
            };
            match self.exchange(&journey, target, body).await {
                Attempt::Answered(response) => return self.relay(response, journey.upgrade),
                Attempt::Failed { rejection, .. } => return Err(rejection),
                Attempt::NeverSent(rejection) => failure = rejection,
            }
        }
        Err(failure)
    }

    /// Asks one target, again if it failed and the request allows that. A request that was sent
    /// stays with its target, whatever happens.
    async fn exchange(&self, journey: &Journey, target: &Target, body: UploadBody) -> Attempt {
        let mut attempt = self.attempt(journey, target, body).await;
        if !journey.may_be_repeated() {
            return attempt;
        }
        for repetition in 0..self.route.retries {
            let delay = FIRST_RETRY_DELAY * 2_u32.pow(repetition);
            let has_time = tokio::time::Instant::now() + delay < journey.deadline;
            if !has_time || !attempt.is_worth_repeating() {
                return attempt;
            }
            sleep(delay).await;
            if self.targets.admit(target, Instant::now()).is_err() {
                return attempt;
            }
            attempt = match self.attempt(journey, target, UploadBody::empty()).await {
                Attempt::NeverSent(rejection) => {
                    Attempt::Failed { rejection, repetition: Repetition::MayHelp }
                }
                sent => sent,
            };
        }
        attempt
    }

    async fn attempt(&self, journey: &Journey, target: &Target, body: UploadBody) -> Attempt {
        let request = match self.upstream_request(journey, body, target) {
            Ok(request) => request,
            Err(rejection) => return Attempt::Failed { rejection, repetition: Repetition::Useless },
        };
        let answer = timeout_at(journey.deadline, self.http.request(request)).await;
        let upload = journey.upload.status();
        if let Some(rejection) = blame_client(upload) {
            return Attempt::Failed { rejection, repetition: Repetition::Useless };
        }
        let now = Instant::now();
        match answer {
            Ok(Ok(response)) => {
                let outcome = if is_failure(response.status()) { Outcome::Failure } else { Outcome::Success };
                self.targets.record(target, outcome, now);
                Attempt::Answered(response)
            }
            // Without a connection nothing was sent, so another target may get the request.
            Ok(Err(error)) if error.is_connect() => {
                target.exclude(now);
                self.targets.record(target, Outcome::Failure, now);
                Attempt::NeverSent(report_unreachable(self.route, target, &error))
            }
            Ok(Err(error)) => {
                self.targets.record(target, Outcome::Failure, now);
                Attempt::Failed {
                    rejection: report_failure(self.route, &error),
                    repetition: Repetition::MayHelp,
                }
            }
            Err(_) if upload == UploadStatus::WaitingForClient => {
                Attempt::Failed { rejection: Rejection::ClientTooSlow, repetition: Repetition::Useless }
            }
            Err(_) => {
                self.targets.record(target, Outcome::Failure, now);
                Attempt::Failed { rejection: Rejection::UpstreamTimedOut, repetition: Repetition::Useless }
            }
        }
    }

    fn upstream_request(
        &self,
        journey: &Journey,
        body: UploadBody,
        target: &Target,
    ) -> Result<Request<UploadBody>, Rejection> {
        let head = &journey.head;
        let mut request = Request::new(body);
        *request.method_mut() = head.method.clone();
        *request.uri_mut() =
            self.route.upstream_uri(&head.uri, target).map_err(|_| Rejection::InvalidPath)?;
        *request.headers_mut() = head.headers.clone();
        headers::prepare_for_upstream(request.headers_mut(), target.authority(), self.visitor)
            .map_err(|_| Rejection::UpstreamFailed)?;
        self.route.request_headers.apply(request.headers_mut());
        if journey.upgrade.is_some() {
            websocket::announce_upgrade(request.headers_mut());
        }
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

fn report_failure(route: &Route, error: &ForwardError) -> Rejection {
    log::problem(&format!("upstream failed on route {}: {}", route.name(), describe(error)));
    Rejection::UpstreamFailed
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

/// The outer error only says "client error"; the cause is in its sources.
fn describe(error: &(dyn Error + 'static)) -> String {
    let messages: Vec<String> = causes(error).map(ToString::to_string).collect();
    messages.join(": ")
}

fn causes<'a>(error: &'a (dyn Error + 'static)) -> impl Iterator<Item = &'a (dyn Error + 'static)> {
    std::iter::successors(Some(error), |error| (**error).source())
}
