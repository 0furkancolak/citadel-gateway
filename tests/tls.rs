//! HTTPS on both sides of the gateway, with certificates made for each test.

#[allow(dead_code, reason = "each test binary uses a different part of the helpers")]
mod support;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;

use rcgen::{CertifiedKey, KeyPair, generate_simple_self_signed};
use support::*;
use tokio_rustls::rustls::crypto::aws_lc_rs::default_provider;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use tokio_rustls::rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
};

struct Identity {
    certificate: TempFile,
    private_key: TempFile,
    pem: Pem,
}

struct Pem {
    certificate: String,
    private_key: String,
}

fn new_pem() -> Pem {
    let CertifiedKey::<KeyPair> { cert, signing_key } =
        generate_simple_self_signed(vec!["localhost".to_owned(), "127.0.0.1".to_owned()]).unwrap();
    Pem { certificate: cert.pem(), private_key: signing_key.serialize_pem() }
}

impl Identity {
    fn new() -> Self {
        let pem = new_pem();
        Self {
            certificate: TempFile::new(&pem.certificate),
            private_key: TempFile::new(&pem.private_key),
            pem,
        }
    }

    fn setting(&self) -> String {
        let (certificate, key) = (self.certificate.0.display(), self.private_key.0.display());
        format!("tls = {{ certificate = \"{certificate}\", private_key = \"{key}\" }}\n")
    }
}

fn trusting(certificate: &str) -> Arc<ClientConfig> {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from_pem_slice(certificate.as_bytes()).unwrap()).unwrap();
    let config = ClientConfig::builder_with_provider(Arc::new(default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(config)
}

fn open_tls(gateway: &Gateway, certificate: &str) -> StreamOwned<ClientConnection, TcpStream> {
    let name = ServerName::try_from("localhost").unwrap();
    StreamOwned::new(ClientConnection::new(trusting(certificate), name).unwrap(), gateway.connect())
}

/// Fails unless the gateway presents exactly this certificate.
fn get_over_tls(gateway: &Gateway, certificate: &str, path: &str) -> std::io::Result<Reply> {
    let mut stream = open_tls(gateway, certificate);
    stream.write_all(get_request(path, KEY).as_bytes())?;
    Ok(Reply::read_from(stream))
}

fn https_gateway(identity: &Identity) -> Gateway {
    Gateway::start_with(&(identity.setting() + &Settings::default().to_toml(echo_upstream())))
}

#[test]
fn clients_can_use_https_and_the_upstream_learns_about_it() {
    let identity = Identity::new();
    let gateway = https_gateway(&identity);
    assert!(gateway.output().contains("listening on https://"));
    let reply = get_over_tls(&gateway, &identity.pem.certificate, "/up").unwrap();
    assert_eq!(reply.status, 200);
    assert!(reply.body.contains("x-forwarded-proto: https\r\n"), "{}", reply.body);
}

#[test]
fn plain_http_on_the_https_port_is_refused_and_does_no_harm() {
    let identity = Identity::new();
    let gateway = https_gateway(&identity);
    let mut stream = gateway.connect();
    stream.write_all(get_request("/up", KEY).as_bytes()).unwrap();
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    assert!(!answer.starts_with(b"HTTP/"));
    gateway.wait_for_output("TLS handshake failed");
    assert!(!gateway.output().contains(KEY));
    assert_eq!(get_over_tls(&gateway, &identity.pem.certificate, "/up").unwrap().status, 200);
}

#[test]
fn a_renewed_certificate_is_picked_up_without_a_restart() {
    let identity = Identity::new();
    let gateway = https_gateway(&identity);
    let mut open_before = open_tls(&gateway, &identity.pem.certificate);
    open_before.write_all(b"GET /up HTTP/1.1\r\n").unwrap();

    std::fs::write(&identity.certificate.0, "half written").unwrap();
    gateway.wait_for_output("certificate not reloaded, the old one stays active");
    assert_eq!(get_over_tls(&gateway, &identity.pem.certificate, "/up").unwrap().status, 200);

    let renewed = new_pem();
    std::fs::write(&identity.private_key.0, &renewed.private_key).unwrap();
    std::fs::write(&identity.certificate.0, &renewed.certificate).unwrap();
    gateway.wait_for_output("certificate reloaded");
    assert_eq!(get_over_tls(&gateway, &renewed.certificate, "/up").unwrap().status, 200);
    assert!(get_over_tls(&gateway, &identity.pem.certificate, "/up").is_err());

    let rest = get_request("/up", KEY).split_once("\r\n").unwrap().1.to_owned();
    open_before.write_all(rest.as_bytes()).unwrap();
    assert_eq!(Reply::read_from(open_before).status, 200, "an open connection survives");
}

#[test]
fn unusable_certificate_files_stop_the_start_without_being_quoted() {
    let (identity, stranger) = (Identity::new(), Identity::new());
    let secret = TempFile::new("pasted-secret");
    let missing = std::path::PathBuf::from("/does/not/exist.pem");
    for (certificate, key, expected) in [
        (&missing, &identity.private_key.0, "cannot read the `certificate` file"),
        (&secret.0, &identity.private_key.0, "the `certificate` file holds no usable PEM certificate"),
        (&identity.certificate.0, &secret.0, "the `private_key` file holds no usable PEM private key"),
        (&identity.certificate.0, &stranger.private_key.0, "cannot be used together"),
    ] {
        let tls = format!("tls = {{ certificate = {certificate:?}, private_key = {key:?} }}\n");
        let config = TempFile::new(&(tls + &Settings::default().to_toml(unused_address())));
        let output = gateway_command().arg(&config.0).output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        let message = String::from_utf8(output.stderr).unwrap();
        assert!(message.contains(expected), "{message}");
        assert!(!message.contains("pasted-secret"), "{message}");
    }
}

/// Answers over TLS with the request it received.
fn https_echo_upstream(pem: &Pem) -> SocketAddr {
    let certificate = CertificateDer::from_pem_slice(pem.certificate.as_bytes()).unwrap();
    let key = PrivateKeyDer::from_pem_slice(pem.private_key.as_bytes()).unwrap();
    let config = ServerConfig::builder_with_provider(Arc::new(default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key)
        .unwrap();
    let config = Arc::new(config);
    upstream(move |stream| {
        let mut stream = StreamOwned::new(ServerConnection::new(config.clone()).unwrap(), stream);
        let mut received = Vec::new();
        let mut byte = [0];
        while !received.ends_with(b"\r\n\r\n") {
            if stream.read_exact(&mut byte).is_err() {
                return;
            }
            received.push(byte[0]);
        }
        let head =
            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", received.len());
        let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&received));
        stream.conn.send_close_notify();
        let _ = stream.flush();
    })
}

#[test]
fn an_https_upstream_is_used_only_if_its_certificate_is_trusted() {
    let identity = Identity::new();
    let upstream = https_echo_upstream(&identity.pem);
    let config = Settings::default().to_toml(upstream).replace("http://", "https://");
    let trust = format!("upstream_ca = {:?}\n", identity.certificate.0);
    let trusting = Gateway::start_with(&(trust + &config));
    let reply = trusting.get("/up/x", KEY);
    assert_eq!(reply.status, 200);
    assert!(reply.body.starts_with("GET /up/x HTTP/1.1\r\n"), "{}", reply.body);

    let stranger = Identity::new();
    let distrusting =
        Gateway::start_with(&(format!("upstream_ca = {:?}\n", stranger.certificate.0) + &config));
    assert_eq!(distrusting.get("/up/x", KEY).status, 502);
    distrusting.wait_for_output("is unreachable");
}
