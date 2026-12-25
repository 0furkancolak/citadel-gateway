//! Request ids, the JSON log and the metrics.

#[allow(dead_code, reason = "each test binary uses a different part of the helpers")]
mod support;

use std::io::Write;
use std::net::TcpStream;

use support::*;

fn toml() -> String {
    Settings::default().to_toml(echo_upstream())
}

fn with_id(path: &str, id: &str) -> String {
    get_request(path, KEY).replace("Host: gateway\r\n", &format!("Host: gateway\r\nX-Request-Id: {id}\r\n"))
}

#[test]
fn every_answer_carries_the_id_that_the_upstream_saw() {
    let gateway = Gateway::start_with(&toml());
    let kept = gateway.exchange(&with_id("/up", "trace-1"));
    assert_eq!(kept.headers("x-request-id"), ["trace-1"]);
    assert!(kept.body.contains("x-request-id: trace-1\r\n"), "{}", kept.body);

    let replaced = gateway.exchange(&with_id("/up", "not \"plain\""));
    let id = replaced.header("x-request-id").unwrap().to_owned();
    assert!(!id.contains('"'));
    assert!(replaced.body.contains(&format!("x-request-id: {id}\r\n")), "{}", replaced.body);

    let refused = gateway.get("/up", "wrong");
    assert_eq!(refused.status, 401);
    assert_ne!(refused.header("x-request-id").unwrap(), id);
}

#[test]
fn the_json_log_describes_requests_without_secrets() {
    let gateway = Gateway::start_with(&("access_log = \"json\"\n".to_owned() + &toml()));
    gateway.exchange(&with_id("/up/x?token=query-secret", "trace-1"));
    gateway.get("/up", "wrong-secret-key");
    gateway.wait_for_output(r#""request_id":"trace-1","address":"127.0.0.1","client":"first","method":"GET","route":"/up","path":"/up/x","status":200,"duration_ms":"#);
    gateway.wait_for_output(r#""client":null,"method":"GET","route":null,"path":"/up","status":401"#);
    let output = gateway.output();
    for secret in [KEY, "query-secret", "wrong-secret-key"] {
        assert!(!output.contains(secret), "{output}");
    }
}

fn metrics_gateway() -> (Gateway, String) {
    let gateway = Gateway::start_with(&("metrics_listen = \"127.0.0.1:0\"\n".to_owned() + &toml()));
    let output = gateway.output();
    let address = output.lines().find_map(|line| line.strip_prefix("metrics on http://")).unwrap();
    let address = address.strip_suffix("/metrics").unwrap().to_owned();
    (gateway, address)
}

fn ask_metrics(address: &str, path: &str, host: &str) -> Reply {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(PATIENCE)).unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").unwrap();
    Reply::read_from(stream)
}

#[test]
fn metrics_are_served_only_on_their_own_address() {
    let (gateway, address) = metrics_gateway();
    gateway.get("/up", KEY);
    gateway.get("/nowhere", KEY);
    gateway.get("/up", "wrong-secret-key");
    let reply = ask_metrics(&address, "/metrics", &address);
    assert_eq!(reply.status, 200);
    for line in [
        r#"citadel_gateway_requests_total{route="/up",key="first",status="2xx"} 1"#,
        r#"citadel_gateway_requests_total{route="-",key="first",status="4xx"} 1"#,
        r#"citadel_gateway_requests_total{route="-",key="-",status="4xx"} 1"#,
        r#"citadel_gateway_request_duration_seconds_count{route="/up"} 1"#,
    ] {
        assert!(reply.body.contains(line), "{line}\n{}", reply.body);
    }
    assert!(reply.body.contains("citadel_gateway_target_up{route=\"/up\",target=\"127.0.0.1:"));
    assert!(!reply.body.contains(KEY) && !reply.body.contains("wrong-secret-key"));

    assert_eq!(gateway.get("/metrics", KEY).status, 404);
    assert_eq!(ask_metrics(&address, "/up", &address).status, 404);
    // Protects against pages that point their own domain at this address.
    assert_eq!(ask_metrics(&address, "/metrics", "evil.example").status, 403);
}

#[test]
fn metrics_continue_after_a_reload() {
    let (gateway, address) = metrics_gateway();
    gateway.get("/up", KEY);
    let config = "metrics_listen = \"127.0.0.1:0\"\n".to_owned() + &toml();
    gateway.reload_with(&config, "config reloaded");
    gateway.get("/up", KEY);
    let reply = ask_metrics(&address, "/metrics", "localhost");
    assert!(reply.body.contains(r#"{route="/up",key="first",status="2xx"} 2"#), "{}", reply.body);
}

#[test]
fn metrics_refuse_an_address_that_others_can_reach() {
    for address in ["0.0.0.0:9464", "192.0.2.1:9464", "[::]:0"] {
        let config = TempFile::new(&(format!("metrics_listen = \"{address}\"\n") + &toml()));
        let output = gateway_command().arg(&config.0).output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8(output.stderr).unwrap().contains("address of this machine only"));
    }
}
