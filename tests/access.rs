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

/// A gateway whose first key may only use the given prefixes.
fn restricted_gateway(allowed_prefixes: &str) -> Gateway {
    let name = "name = \"first\"";
    let restricted = format!("{name}\nallowed_prefixes = {allowed_prefixes}");
    Gateway::start_with(&Settings::default().to_toml(echo_upstream()).replace(name, &restricted))
}

#[test]
fn a_restricted_key_gets_403_outside_its_prefixes() {
    let gateway = restricted_gateway(r#"["/up/public", "/strip"]"#);
    for path in ["/up/public", "/up/public/a", "/up/%70ublic/a", "/up/public//a", "/strip/a"] {
        assert_eq!(gateway.get(path, KEY).status, 200, "{path}");
    }
    for path in ["/up", "/up/private", "/up/public-old", "/up//public", "//up/public", "/up/public%2Fa"] {
        assert_eq!(gateway.get(path, KEY).status, 403, "{path}");
    }
    // Unknown paths look the same, so a restricted key cannot probe the routes.
    assert_eq!(gateway.get("/nowhere", KEY).status, 403);
    assert_eq!(gateway.get("/up/private", OTHER_KEY).status, 200);
}

#[test]
fn dot_segments_do_not_escape_the_allowed_prefixes() {
    let gateway = restricted_gateway(r#"["/up/public"]"#);
    for path in [
        "/up/public/../private",
        "/up/public/%2e%2e/private",
        "/up/public/%252e%252e/private",
        "/up/public%2f..%2fprivate",
        "/up/public/..;/private",
        "/up/public//../../private",
    ] {
        let status = gateway.get(path, KEY).status;
        assert!([400, 403].contains(&status), "{path}: {status}");
    }
}

fn request_without_key(method: &str, path: &str) -> String {
    format!("{method} {path} HTTP/1.1\r\nHost: gateway\r\nConnection: close\r\n\r\n")
}

#[test]
fn the_health_check_needs_no_key() {
    let gateway = Gateway::start(Settings::default(), unused_address());
    let reply = gateway.exchange(&request_without_key("GET", "/healthz"));
    assert_eq!((reply.status, reply.body.as_str()), (200, r#"{"status":"ok"}"#));
    assert_eq!(gateway.exchange(&request_without_key("HEAD", "/healthz")).status, 200);
    assert_eq!(gateway.exchange(&request_without_key("POST", "/healthz")).status, 401);
    assert_eq!(gateway.exchange(&request_without_key("GET", "/healthz/x")).status, 401);
}

#[test]
fn the_health_check_can_be_disabled() {
    let config = Settings::default().to_toml(echo_upstream());
    let gateway = Gateway::start_with(&format!("health_check = false\n{config}"));
    assert_eq!(gateway.exchange(&request_without_key("GET", "/healthz")).status, 401);
}

#[test]
fn a_route_that_covers_the_health_path_still_serves_requests_with_a_key() {
    let config = Settings::default().to_toml(echo_upstream()).replace("\"/up\"", "\"/\"");
    let gateway = Gateway::start_with(&config);
    assert!(gateway.get("/healthz", KEY).body.starts_with("GET /healthz "));
}

#[test]
fn wrong_keys_are_limited_per_address() {
    let config = Settings::default().to_toml(echo_upstream());
    let limit = "failed_key_limit = { requests_per_second = 0.01, burst = 2 }";
    let gateway = Gateway::start_with(&format!("{limit}\n{config}"));

    // Good requests and requests without any key are not guesses.
    for _ in 0..4 {
        assert_eq!(gateway.get("/up", KEY).status, 200);
        assert_eq!(gateway.exchange(&request_without_key("GET", "/up")).status, 401);
    }
    assert_eq!(gateway.get("/up", "wrong-1").status, 401);
    assert_eq!(gateway.get("/up", "wrong-2").status, 401);
    let blocked = gateway.get("/up", "wrong-3");
    assert_eq!(blocked.status, 429);
    assert!(blocked.header("retry-after").is_some());
    // Answering a correct guess would make the limit pointless.
    assert_eq!(gateway.get("/up", KEY).status, 429);
    assert_eq!(gateway.exchange(&request_without_key("GET", "/healthz")).status, 200);
}
