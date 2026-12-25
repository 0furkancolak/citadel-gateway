//! TLS on both sides of the gateway. The protocol itself is the work of `rustls`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::crypto::{CryptoProvider, aws_lc_rs};
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio_rustls::rustls::{ClientConfig, RootCertStore, ServerConfig};

/// The only protocol the gateway speaks inside TLS.
const HTTP_1_1: &[u8] = b"http/1.1";

/// PEM files of the gateway's own certificate chain and its key.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TlsFiles {
    certificate: PathBuf,
    private_key: PathBuf,
}

impl TlsFiles {
    pub fn paths(&self) -> [&PathBuf; 2] {
        [&self.certificate, &self.private_key]
    }

    pub fn paths_mut(&mut self) -> [&mut PathBuf; 2] {
        [&mut self.certificate, &mut self.private_key]
    }

    /// Fails unless the certificate can be used with the key.
    pub fn load(&self) -> Result<TlsAcceptor, String> {
        let chain = read_certificates(&self.certificate, "certificate")?;
        let key = read_private_key(&self.private_key)?;
        let mut config = ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(|error| format!("cannot set up TLS: {error}"))?
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .map_err(|error| format!("`certificate` and `private_key` cannot be used together: {error}"))?;
        config.alpn_protocols = vec![HTTP_1_1.to_vec()];
        Ok(TlsAcceptor::from(Arc::new(config)))
    }
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(aws_lc_rs::default_provider())
}

/// File contents and paths stay out of the message, like every other config value.
fn read_certificates(path: &Path, field: &str) -> Result<Vec<CertificateDer<'static>>, String> {
    let text = fs::read(path).map_err(|error| format!("cannot read the `{field}` file: {error}"))?;
    let certificates: Result<Vec<_>, _> = CertificateDer::pem_slice_iter(&text).collect();
    match certificates {
        Ok(certificates) if !certificates.is_empty() => Ok(certificates),
        _ => Err(format!("the `{field}` file holds no usable PEM certificate")),
    }
}

fn read_private_key(path: &Path) -> Result<PrivateKeyDer<'static>, String> {
    let text = fs::read(path).map_err(|error| format!("cannot read the `private_key` file: {error}"))?;
    PrivateKeyDer::from_pem_slice(&text)
        .map_err(|_| "the `private_key` file holds no usable PEM private key".to_owned())
}

/// Trusts the roots of the operating system and those in `extra_roots`.
pub fn client_config(extra_roots: Option<&Path>) -> Result<ClientConfig, String> {
    let mut roots = RootCertStore::empty();
    // Unreadable system roots only matter if nothing at all can be trusted.
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    if let Some(path) = extra_roots {
        for certificate in read_certificates(path, "upstream_ca")? {
            roots
                .add(certificate)
                .map_err(|error| format!("the `upstream_ca` file holds an unusable certificate: {error}"))?;
        }
    }
    if roots.is_empty() {
        return Err("no root certificate to check https upstreams with: set `upstream_ca`".to_owned());
    }
    with_roots(roots)
}

/// Enough for a config without https upstreams.
pub fn client_config_without_roots() -> Result<ClientConfig, String> {
    with_roots(RootCertStore::empty())
}

fn with_roots(roots: RootCertStore) -> Result<ClientConfig, String> {
    let config = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|error| format!("cannot set up TLS: {error}"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(config)
}
