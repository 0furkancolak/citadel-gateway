//! Keys, rate limits and routing as seen by a client.

#[allow(dead_code, reason = "each test binary uses a different part of the helpers")]
mod support;

use support::*;

#[test]
fn a_missing_or_wrong_key_gets_401_and_never_reaches_the_upstream() {
    let upstream = upstream(|_| panic!("the upstream must not be contacted"));
    let gateway = Gateway::start(Settings::default(), upstream);

    let missing = gateway.exchange("GET /up HTTP/1.1\r\nHost: g\r\nConnection: close\r\n\r\n");
    assert_eq!(missing.status, 401);
    assert_eq!(missing.header("www-authenticate"), Some("ApiKey"));
    assert!(missing.body.contains("X-API-Key"));

    assert_eq!(gateway.get("/up", "wrong-key").status, 401);
    // Unknown paths look the same to a stranger, so routes cannot be probed.
    assert_eq!(gateway.get("/nowhere", "wrong-key").status, 401);
}

#[test]
fn the_rate_limit_is_counted_per_key() {
    let settings = Settings { burst: 2, ..Settings::default() };
    let gateway = Gateway::start(settings, echo_upstream());

    assert_eq!(gateway.get("/up", KEY).status, 200);
    assert_eq!(gateway.get("/up", KEY).status, 200);
    let limited = gateway.get("/up", KEY);
    assert_eq!(limited.status, 429);
    let wait: u64 = limited.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=100).contains(&wait), "{wait}");

    assert_eq!(gateway.get("/up", OTHER_KEY).status, 200);
}

#[test]
fn paths_are_routed_kept_or_stripped() {
    let gateway = Gateway::start(Settings::default(), echo_upstream());
    let kept = gateway.get("/up/a%20b?q=1&r=%2F", KEY);
    assert!(kept.body.starts_with("GET /up/a%20b?q=1&r=%2F HTTP/1.1\r\n"), "{}", kept.body);
    let stripped = gateway.get("/strip/x?q=1", KEY);
    assert!(stripped.body.starts_with("GET /x?q=1 HTTP/1.1\r\n"), "{}", stripped.body);
}

#[test]
fn unknown_and_escaping_paths_are_refused() {
    let gateway = Gateway::start(Settings::default(), echo_upstream());
    assert_eq!(gateway.get("/upper", KEY).status, 404);
    assert_eq!(gateway.get("/strip/../admin", KEY).status, 400);
    assert_eq!(gateway.get("/strip/%2e%2E/admin", KEY).status, 400);
    let connect =
        format!("CONNECT up:80 HTTP/1.1\r\nHost: up:80\r\nX-API-Key: {KEY}\r\nConnection: close\r\n\r\n");
    assert_eq!(gateway.exchange(&connect).status, 404);
}

#[test]
fn keys_and_query_strings_are_not_logged() {
    let gateway = Gateway::start(Settings::default(), echo_upstream());
    gateway.get("/up?token=query-secret", KEY);
    gateway.get("/up", "wrong-secret-key");
    gateway.wait_for_output("200 GET /up client=first");
    gateway.wait_for_output("401 GET /up client=-");
    let output = gateway.output();
    for secret in [KEY, "query-secret", "wrong-secret-key"] {
        assert!(!output.contains(secret), "{output}");
    }
}
