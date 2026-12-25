//! Weights, health checks, retries and the circuit breaker.

#[allow(dead_code, reason = "each test binary uses a different part of the helpers")]
mod support;

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use support::*;

const UNAVAILABLE: &str =
    "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy";

fn config(targets: &[String], settings: &str) -> String {
    let single = unused_address();
    let toml = Settings::default().to_toml(single).replacen(
        &format!("upstream = \"http://{single}\""),
        &format!("upstreams = [{}]", targets.join(", ")),
        1,
    );
    with_route_settings(&toml, settings)
}

fn url(address: SocketAddr) -> String {
    format!("\"http://{address}\"")
}

fn named_upstream(name: &'static str) -> SocketAddr {
    upstream(move |mut stream| {
        read_request(&mut stream);
        respond_ok(&mut stream, name);
    })
}

/// Fails as often as told, then works. Counts the requests it received.
fn recovering_upstream(failures: usize, failure: &'static str) -> (SocketAddr, Arc<AtomicUsize>) {
    let received = Arc::new(AtomicUsize::new(0));
    let counter = received.clone();
    let address = upstream(move |mut stream| {
        if read_request(&mut stream).is_empty() {
            return;
        }
        if counter.fetch_add(1, Ordering::SeqCst) < failures {
            respond(&mut stream, failure);
        } else {
            respond_ok(&mut stream, "recovered");
        }
    });
    (address, received)
}

#[test]
fn a_heavier_target_gets_more_requests() {
    let heavy = format!("{{ url = {}, weight = 3 }}", url(named_upstream("a")));
    let gateway = Gateway::start_with(&config(&[heavy, url(named_upstream("b"))], ""));
    let answers: Vec<String> = (0..8).map(|_| gateway.get("/up", KEY).body).collect();
    assert_eq!(answers.concat(), "aabaaaba");
}

#[test]
fn an_unhealthy_target_is_left_out_until_its_check_succeeds_again() {
    let is_well = Arc::new(AtomicBool::new(true));
    let answer = is_well.clone();
    let sick = upstream(move |mut stream| {
        let request = read_request(&mut stream);
        if !request.starts_with("GET /health?deep=1 ") {
            respond_ok(&mut stream, "a");
        } else if answer.load(Ordering::SeqCst) {
            assert!(!request.contains("x-api-key"));
            respond_ok(&mut stream, "");
        } else {
            respond(&mut stream, UNAVAILABLE);
        }
    });
    let checks = "health_path = \"/health?deep=1\"\nhealth_interval_ms = 50\nhealth_threshold = 2";
    let gateway = Gateway::start_with(&config(&[url(sick), url(named_upstream("b"))], checks));
    let answers = || (0..4).map(|_| gateway.get("/up", KEY).body).collect::<String>();
    assert_eq!(answers().matches('a').count(), 2);
    is_well.store(false, Ordering::SeqCst);
    gateway.wait_for_output(&format!("target {sick} of route /up is unhealthy"));
    // The other target answers `/health?deep=1` with 200 as well.
    assert_eq!(answers(), "bbbb");
    is_well.store(true, Ordering::SeqCst);
    gateway.wait_for_output(&format!("target {sick} of route /up is healthy again"));
    assert_eq!(answers().matches('a').count(), 2);
}

#[test]
fn checks_stop_when_a_reload_removes_them() {
    let (target, received) = recovering_upstream(0, "");
    let checks = "health_path = \"/health\"\nhealth_interval_ms = 20";
    let gateway = Gateway::start_with(&config(&[url(target)], checks));
    wait_until("some checks", || received.load(Ordering::SeqCst) > 2);
    gateway.reload_with(&config(&[url(target)], ""), "config reloaded");
    // A check that was already on its way may still arrive.
    std::thread::sleep(std::time::Duration::from_millis(200));
    let before = received.load(Ordering::SeqCst);
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(received.load(Ordering::SeqCst), before);
}

#[test]
fn a_safe_request_is_repeated_at_its_own_target_only() {
    for failure in [UNAVAILABLE, ""] {
        let (target, received) = recovering_upstream(2, failure);
        let bystander = upstream(|_| panic!("a sent request must not move to another target"));
        let gateway = Gateway::start_with(&config(&[url(target), url(bystander)], "retries = 2"));
        assert_eq!(gateway.get("/up", KEY).body, "recovered");
        assert_eq!(received.load(Ordering::SeqCst), 3);
    }
}

#[test]
fn retries_end_with_the_last_answer() {
    let (target, received) = recovering_upstream(usize::MAX, UNAVAILABLE);
    let gateway = Gateway::start_with(&config(&[url(target)], "retries = 1"));
    let reply = gateway.get("/up", KEY);
    assert_eq!((reply.status, reply.body.as_str()), (503, "busy"));
    assert_eq!(received.load(Ordering::SeqCst), 2);
}

#[test]
fn requests_that_may_change_something_are_never_repeated() {
    let head = format!("HTTP/1.1\r\nHost: g\r\nX-API-Key: {KEY}\r\nConnection: close\r\n");
    for request in [
        format!("POST /up {head}Content-Length: 0\r\n\r\n"),
        format!("DELETE /up {head}\r\n"),
        format!("GET /up {head}Content-Length: 2\r\n\r\nhi"),
    ] {
        let (target, received) = recovering_upstream(usize::MAX, UNAVAILABLE);
        let gateway = Gateway::start_with(&config(&[url(target)], "retries = 3"));
        assert_eq!(gateway.exchange(&request).status, 503);
        assert_eq!(received.load(Ordering::SeqCst), 1, "{request}");
    }
}

#[test]
fn an_open_circuit_spares_the_upstream_and_closes_after_a_good_trial() {
    let (target, received) = recovering_upstream(2, UNAVAILABLE);
    let breaker = "circuit_breaker = { failures = 2, open_ms = 700 }";
    let gateway = Gateway::start_with(&config(&[url(target)], breaker));
    assert_eq!(gateway.get("/up", KEY).body, "busy");
    assert_eq!(gateway.get("/up", KEY).body, "busy");
    let refused = gateway.get("/up", KEY);
    assert_eq!((refused.status, refused.header("retry-after")), (503, Some("1")));
    assert!(refused.body.contains("keeps failing"), "{}", refused.body);
    assert_eq!(received.load(Ordering::SeqCst), 2);
    wait_until("the circuit to close", || gateway.get("/up", KEY).body == "recovered");
    assert_eq!(gateway.get("/up", KEY).body, "recovered");
}

#[test]
fn an_open_circuit_sends_requests_to_the_other_target() {
    let (broken, received) = recovering_upstream(usize::MAX, UNAVAILABLE);
    let breaker = "circuit_breaker = { failures = 1, open_ms = 60000 }";
    let gateway = Gateway::start_with(&config(&[url(broken), url(named_upstream("b"))], breaker));
    let answers: String = (0..5).map(|_| gateway.get("/up", KEY).body).collect();
    assert_eq!(answers, "busybbbb");
    assert_eq!(received.load(Ordering::SeqCst), 1);
}
