//! What a single route can do differently from the rest of the gateway.

#[allow(dead_code, reason = "each test binary uses a different part of the helpers")]
mod support;

use support::*;

fn gateway_with(settings: &str) -> Gateway {
    Gateway::start_with(&with_route_settings(&Settings::default().to_toml(echo_upstream()), settings))
}

fn post(path: &str, body: &str) -> String {
    let length = body.len();
    format!(
        "POST {path} HTTP/1.1\r\nHost: g\r\nX-API-Key: {KEY}\r\nConnection: close\r\nContent-Length: {length}\r\n\r\n{body}"
    )
}

#[test]
fn a_route_rate_limit_is_shared_by_all_keys_and_survives_a_reload() {
    let limit = "rate_limit = { requests_per_second = 0.01, burst = 2 }";
    let config = with_route_settings(&Settings::default().to_toml(echo_upstream()), limit);
    let gateway = Gateway::start_with(&config);
    assert_eq!(gateway.get("/up", KEY).status, 200);
    assert_eq!(gateway.get("/up", OTHER_KEY).status, 200);
    let limited = gateway.get("/up", KEY);
    assert_eq!(limited.status, 429);
    assert!(limited.header("retry-after").is_some());
    assert_eq!(gateway.get("/strip", KEY).status, 200);
    gateway.reload_with(&config, "config reloaded");
    assert_eq!(gateway.get("/up", OTHER_KEY).status, 429);
}

#[test]
fn a_route_has_its_own_body_limit() {
    let gateway = gateway_with("max_body_bytes = 3");
    assert_eq!(gateway.exchange(&post("/up", "abc")).status, 200);
    assert_eq!(gateway.exchange(&post("/up", "abcd")).status, 413);
    let chunked = post("/up", "").replace("Content-Length: 0\r\n\r\n", "Transfer-Encoding: chunked\r\n\r\n");
    assert_eq!(gateway.exchange(&(chunked + "4\r\nabcd\r\n0\r\n\r\n")).status, 413);
    assert_eq!(gateway.exchange(&post("/strip", "abcd")).status, 200);
}

#[test]
fn a_route_has_its_own_timeouts() {
    let silent = upstream(|mut stream| {
        let request = read_request(&mut stream);
        if request.starts_with("GET /up/partial") {
            respond(&mut stream, "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\npart");
        }
        wait_for_close(&mut stream);
    });
    let settings = "upstream_timeout_ms = 200\nstream_idle_timeout_ms = 200";
    let config = with_route_settings(&Settings::default().to_toml(silent), settings);
    let gateway = Gateway::start_with(&config);
    assert_eq!(gateway.get("/up", KEY).status, 504);
    assert_eq!(gateway.get("/up/partial", KEY).body, "part");
}

#[test]
fn a_longer_route_timeout_is_not_cut_by_the_general_one() {
    let slow = upstream(|mut stream| {
        read_request(&mut stream);
        std::thread::sleep(std::time::Duration::from_millis(900));
        respond_ok(&mut stream, "late");
    });
    let general = Settings { upstream_timeout_ms: 200, stream_idle_timeout_ms: 200, ..Settings::default() };
    let config = with_route_settings(&general.to_toml(slow), "upstream_timeout_ms = 15000");
    let gateway = Gateway::start_with(&config);
    assert_eq!(gateway.get("/up", KEY).body, "late");
    assert_eq!(gateway.get("/strip", KEY).status, 504);
}

#[test]
fn headers_are_set_and_removed_in_both_directions() {
    let upstream = upstream(|mut stream| {
        let request = read_request(&mut stream);
        let head = "HTTP/1.1 200 OK\r\nServer: secret-version\r\nX-Kept: 1\r\nConnection: close\r\n";
        respond(&mut stream, &format!("{head}Content-Length: {}\r\n\r\n{request}", request.len()));
    });
    let settings = r#"
request_headers = { set = { Authorization = "Bearer for-upstream" }, remove = ["Cookie"] }
response_headers = { set = { X-Frame-Options = "DENY" }, remove = ["Server"] }
"#;
    let gateway = Gateway::start_with(&with_route_settings(&Settings::default().to_toml(upstream), settings));
    // The client must not get rid of a header by calling it hop-by-hop.
    let request = get_request("/up", KEY).replace(
        "Connection: close\r\n",
        "Connection: close, Authorization\r\nAuthorization: Bearer forged\r\nCookie: a=b\r\n",
    );
    let reply = gateway.exchange(&request);
    assert!(reply.body.contains("authorization: Bearer for-upstream\r\n"), "{}", reply.body);
    assert!(!reply.body.contains("forged") && !reply.body.contains("cookie"), "{}", reply.body);
    assert_eq!(reply.header("x-frame-options"), Some("DENY"));
    assert_eq!((reply.header("server"), reply.header("x-kept")), (None, Some("1")));
}

const BY_HOST: &str = r#"
[[routes]]
host = "docs.example"
prefix = "/"
respond = { status = 200, body = "docs" }

[[routes]]
host = "docs.example"
prefix = "/up"
respond = { status = 418, body = "<b>teapot</b>", content_type = "text/html" }
"#;

#[test]
fn the_host_selects_the_route() {
    let gateway = Gateway::start_with(&(Settings::default().to_toml(echo_upstream()) + BY_HOST));
    let get = |host: &str, path: &str| {
        gateway.exchange(&get_request(path, KEY).replace("Host: gateway", &format!("Host: {host}")))
    };
    assert_eq!(get("docs.example", "/any").body, "docs");
    let teapot = get("DOCS.example:8080", "/up");
    assert_eq!((teapot.status, teapot.body.as_str()), (418, "<b>teapot</b>"));
    assert_eq!(teapot.header("content-type"), Some("text/html"));
    assert_eq!(get("other.example", "/up").status, 200);
    assert_eq!(get("other.example", "/any").status, 404);
    // An ambiguous host must not select a route on which gateway and upstream could disagree.
    assert_eq!(get("docs.example\r\nHost: other.example", "/any").status, 404);
    // The path rules hold on routes with a host too.
    assert_eq!(get("docs.example", "/a/%2e%2e/up").status, 400);
}

#[test]
fn a_fixed_reply_still_needs_a_key() {
    let gateway = Gateway::start_with(&(Settings::default().to_toml(echo_upstream()) + BY_HOST));
    let request = get_request("/", "wrong").replace("Host: gateway", "Host: docs.example");
    assert_eq!(gateway.exchange(&request).status, 401);
}

#[test]
fn a_path_under_maintenance_never_reaches_the_upstream() {
    let upstream = upstream(|_| panic!("the upstream must not be contacted"));
    let config = with_route_settings(&Settings::default().to_toml(upstream), "maintenance = true");
    let gateway = Gateway::start_with(&config);
    let reply = gateway.get("/up", KEY);
    assert_eq!(reply.status, 503);
    assert!(reply.body.contains("maintenance"));
    assert_eq!(gateway.get("/up", "wrong").status, 401);
}
