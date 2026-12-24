//! Cross-origin requests from browsers.

#[allow(dead_code, reason = "each test binary uses a different part of the helpers")]
mod support;

use support::*;

const APP: &str = "https://app.example";

/// The `/up` route gets the policy, `/strip` stays without one.
fn gateway_with_cors(policy: &str) -> Gateway {
    let upstream = upstream(|mut stream| {
        read_request(&mut stream);
        respond(
            &mut stream,
            "HTTP/1.1 200 OK\r\nAccess-Control-Allow-Origin: https://upstream.example\r\n\
             Access-Control-Allow-Credentials: true\r\nVary: Accept\r\nContent-Length: 2\r\n\
             Connection: close\r\n\r\nok",
        );
    });
    let config = Settings { burst: 5, ..Settings::default() }.to_toml(upstream);
    let route = "prefix = \"/up\"\n";
    Gateway::start_with(&config.replace(route, &format!("{route}cors = {policy}\n")))
}

fn listed() -> Gateway {
    gateway_with_cors(r#"{ allowed_origins = ["https://app.example", "http://localhost:3000"] }"#)
}

fn preflight(path: &str, origin: &str) -> String {
    format!(
        "OPTIONS {path} HTTP/1.1\r\nHost: gateway\r\nOrigin: {origin}\r\nConnection: close\r\n\
         Access-Control-Request-Method: PUT\r\nAccess-Control-Request-Headers: x-api-key,content-type\r\n\r\n"
    )
}

fn get_from(origin: &str, key: &str) -> String {
    get_request("/up", key).replacen("\r\n", &format!("\r\nOrigin: {origin}\r\n"), 1)
}

#[test]
fn a_preflight_from_an_allowed_origin_needs_no_key() {
    let gateway = listed();
    for origin in [APP, "http://localhost:3000"] {
        let reply = gateway.exchange(&preflight("/up/x", origin));
        assert_eq!((reply.status, reply.body.as_str()), (204, ""));
        assert_eq!(reply.header("access-control-allow-origin"), Some(origin));
        assert_eq!(reply.header("access-control-allow-methods"), Some("PUT"));
        assert_eq!(reply.header("access-control-allow-headers"), Some("x-api-key,content-type"));
        assert_eq!(reply.header("access-control-allow-credentials"), None);
        assert!(reply.header("access-control-max-age").is_some());
    }
}

#[test]
fn other_preflights_still_need_a_key() {
    let gateway = listed();
    for origin in ["https://evil.example", "https://app.example.evil.example", "http://app.example", "null"] {
        let reply = gateway.exchange(&preflight("/up", origin));
        assert_eq!(reply.status, 401, "{origin}");
        assert_eq!(reply.header("access-control-allow-origin"), None, "{origin}");
    }
    assert_eq!(gateway.exchange(&preflight("/strip", APP)).status, 401);
    assert_eq!(gateway.exchange(&preflight("/nowhere", APP)).status, 401);
    let plain_options =
        "OPTIONS /up HTTP/1.1\r\nHost: g\r\nOrigin: https://app.example\r\nConnection: close\r\n\r\n";
    assert_eq!(gateway.exchange(plain_options).status, 401);
}

#[test]
fn the_gateway_policy_replaces_the_one_of_the_upstream() {
    let gateway = listed();
    let allowed = gateway.exchange(&get_from(APP, KEY));
    assert_eq!(allowed.header("access-control-allow-origin"), Some(APP));
    assert_eq!(allowed.header("access-control-allow-credentials"), None);
    let vary: Vec<&str> = allowed.headers("vary");
    assert_eq!(vary, ["Accept", "Origin"]);

    let foreign = gateway.exchange(&get_from("https://evil.example", KEY));
    assert_eq!(foreign.status, 200);
    assert_eq!(foreign.header("access-control-allow-origin"), None);
    assert!(foreign.headers("vary").contains(&"Origin"));

    let untouched = gateway.get("/strip", KEY);
    assert_eq!(untouched.header("access-control-allow-origin"), Some("https://upstream.example"));
}

#[test]
fn errors_are_readable_for_allowed_origins() {
    let gateway = listed();
    let unauthorized = gateway.exchange(&get_from(APP, "wrong"));
    assert_eq!(unauthorized.status, 401);
    assert_eq!(unauthorized.header("access-control-allow-origin"), Some(APP));
    for _ in 0..5 {
        gateway.get("/up", KEY);
    }
    let limited = gateway.exchange(&get_from(APP, KEY));
    assert_eq!(limited.status, 429);
    assert_eq!(limited.header("access-control-allow-origin"), Some(APP));
}

#[test]
fn credentials_are_allowed_only_when_configured() {
    let gateway =
        gateway_with_cors(r#"{ allowed_origins = ["https://app.example"], allow_credentials = true }"#);
    for request in [preflight("/up", APP), get_from(APP, KEY)] {
        let reply = gateway.exchange(&request);
        assert_eq!(reply.header("access-control-allow-origin"), Some(APP));
        assert_eq!(reply.header("access-control-allow-credentials"), Some("true"));
    }
    let foreign = gateway.exchange(&get_from("https://evil.example", KEY));
    assert_eq!(foreign.header("access-control-allow-credentials"), None);
}

#[test]
fn a_wildcard_allows_every_origin_without_credentials() {
    let gateway = gateway_with_cors(r#"{ allowed_origins = ["*"] }"#);
    for request in [preflight("/up", "https://any.example"), get_from("https://any.example", KEY)] {
        let reply = gateway.exchange(&request);
        assert_eq!(reply.header("access-control-allow-origin"), Some("*"));
        assert_eq!(reply.header("access-control-allow-credentials"), None);
    }
}
