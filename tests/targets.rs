//! Several upstream targets behind one route.

#[allow(dead_code, reason = "each test binary uses a different part of the helpers")]
mod support;

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use support::*;

fn gateway_with_targets(targets: &[SocketAddr]) -> Gateway {
    let list: Vec<String> = targets.iter().map(|target| format!("\"http://{target}\"")).collect();
    let single = targets[0];
    let config = Settings::default().to_toml(single).replacen(
        &format!("upstream = \"http://{single}\""),
        &format!("upstreams = [{}]", list.join(", ")),
        1,
    );
    Gateway::start_with(&config)
}

fn named_upstream(name: &'static str) -> SocketAddr {
    upstream(move |mut stream| {
        read_request(&mut stream);
        respond_ok(&mut stream, name);
    })
}

fn post(framing_and_body: &str) -> String {
    format!(
        "POST /up HTTP/1.1\r\nHost: gateway\r\nX-API-Key: {KEY}\r\nConnection: close\r\n{framing_and_body}"
    )
}

#[test]
fn requests_take_turns() {
    let gateway = gateway_with_targets(&[named_upstream("a"), named_upstream("b"), named_upstream("c")]);
    let answers: Vec<String> = (0..6).map(|_| gateway.get("/up", KEY).body).collect();
    assert_eq!(answers.concat(), "abcabc");
}

#[test]
fn an_unreachable_target_is_skipped_for_a_while() {
    let dead = unused_address();
    let gateway = gateway_with_targets(&[dead, named_upstream("alive")]);
    for _ in 0..6 {
        assert_eq!(gateway.get("/up", KEY).body, "alive");
    }
    gateway.wait_for_output(&format!("upstream failed on route /up: target {dead} is unreachable"));
    let attempts = gateway.output().matches("is unreachable").count();
    assert_eq!(attempts, 1, "a skipped target must not be tried on every request");
}

#[test]
fn an_upload_survives_the_move_to_another_target() {
    for (body, expected) in [
        ("Content-Length: 5\r\n\r\nhello", "\r\n\r\nhello"),
        ("Transfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n", "5\r\nhello\r\n0\r\n\r\n"),
    ] {
        let alive = echo_upstream();
        let gateway = gateway_with_targets(&[unused_address(), alive]);
        let reply = gateway.exchange(&post(body));
        assert_eq!(reply.status, 200);
        assert!(reply.body.ends_with(expected), "{}", reply.body);
        assert!(reply.body.contains(&format!("host: {alive}\r\n")), "{}", reply.body);
        assert_eq!(reply.body.matches("x-forwarded-for").count(), 1, "{}", reply.body);
    }
}

#[test]
fn a_request_that_was_sent_is_never_repeated() {
    let received = Arc::new(AtomicUsize::new(0));
    let targets = [(); 2].map(|()| {
        let received = received.clone();
        // Takes the request, then breaks the connection without an answer.
        upstream(move |mut stream| {
            if !read_request(&mut stream).is_empty() {
                received.fetch_add(1, Ordering::SeqCst);
            }
        })
    });
    let gateway = gateway_with_targets(&targets);
    let reply = gateway.exchange(&post("Content-Length: 5\r\n\r\nhello"));
    assert_eq!(reply.status, 502);
    assert_eq!(received.load(Ordering::SeqCst), 1);
}

#[test]
fn a_route_without_any_reachable_target_gets_502() {
    let gateway = gateway_with_targets(&[unused_address(), unused_address()]);
    for _ in 0..3 {
        assert_eq!(gateway.get("/up", KEY).status, 502);
    }
}
