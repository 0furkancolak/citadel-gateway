//! The pooled HTTP client that talks to the upstreams.

use std::path::Path;
use std::time::Duration;

use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::{TokioExecutor, TokioTimer};

use crate::body::UploadBody;
use crate::routes::Route;
use crate::targets::Targets;
use crate::tls;

pub type UpstreamClient = Client<HttpsConnector<HttpConnector>, UploadBody>;

const MAX_CONNECT_TIME: Duration = Duration::from_secs(3);

pub fn build(
    routes: &[Route],
    extra_roots: Option<&Path>,
    upstream_timeout: Duration,
) -> Result<UpstreamClient, String> {
    let uses_https = routes.iter().filter_map(Route::targets).any(Targets::use_https);
    let tls = if uses_https { tls::client_config(extra_roots)? } else { tls::client_config_without_roots()? };
    let mut tcp = HttpConnector::new();
    tcp.enforce_http(false);
    // Leaves time for another target when one does not even refuse the connection.
    tcp.set_connect_timeout(Some(MAX_CONNECT_TIME.min(upstream_timeout / 2)));
    let connector =
        HttpsConnectorBuilder::new().with_tls_config(tls).https_or_http().enable_http1().wrap_connector(tcp);
    Ok(Client::builder(TokioExecutor::new()).pool_timer(TokioTimer::new()).build(connector))
}
