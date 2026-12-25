//! Rules about who a client is: its address, its key's lifetime and its quota.

#[allow(dead_code, reason = "each test binary uses a different part of the helpers")]
mod support;

use support::*;

fn toml() -> String {
    Settings::default().to_toml(echo_upstream())
}

fn with_key_settings(toml: &str, settings: &str) -> String {
    let name = "name = \"first\"";
    toml.replace(name, &format!("{name}\n{settings}"))
}

fn forwarded(path: &str, key: &str, address: &str) -> String {
    get_request(path, key)
        .replace("Host: gateway\r\n", &format!("Host: gateway\r\nX-Forwarded-For: {address}\r\n"))
}

#[test]
fn refused_addresses_get_403_before_anything_else() {
    for rules in ["denied_ips = [\"127.0.0.0/8\"]\n", "allowed_ips = [\"192.0.2.0/24\"]\n"] {
        let gateway = Gateway::start_with(&(rules.to_owned() + &toml()));
        assert_eq!(gateway.get("/up", KEY).status, 403);
        assert_eq!(gateway.get("/up", "wrong").status, 403);
        let health = "GET /healthz HTTP/1.1\r\nHost: g\r\nConnection: close\r\n\r\n";
        assert_eq!(gateway.exchange(health).status, 403);
        // Without trusted proxies the header is only a claim.
        assert_eq!(gateway.exchange(&forwarded("/up", KEY, "192.0.2.1")).status, 403);
    }
}

#[test]
fn a_trusted_proxy_speaks_for_its_clients() {
    let rules = "trusted_proxies = [\"127.0.0.1\"]\ndenied_ips = [\"198.51.100.0/24\"]\n";
    let gateway = Gateway::start_with(&(rules.to_owned() + &toml()));
    let reply = gateway.exchange(&forwarded("/up", KEY, "192.0.2.1"));
    assert_eq!(reply.status, 200);
    assert!(reply.body.contains("x-forwarded-for: 192.0.2.1\r\n"), "{}", reply.body);
    assert_eq!(gateway.exchange(&forwarded("/up", KEY, "192.0.2.1, 198.51.100.7")).status, 403);
    // The client's own claim stands left of what the proxy added.
    assert_eq!(gateway.exchange(&forwarded("/up", KEY, "198.51.100.7, 192.0.2.1")).status, 200);
}

#[test]
fn claims_of_an_untrusted_peer_do_not_reach_the_upstream() {
    let gateway = Gateway::start_with(&("trusted_proxies = [\"192.0.2.1\"]\n".to_owned() + &toml()));
    let reply = gateway.exchange(&forwarded("/up", KEY, "10.1.1.1"));
    assert!(!reply.body.contains("10.1.1.1"), "{}", reply.body);
    assert!(reply.body.contains("x-forwarded-for: 127.0.0.1\r\n"), "{}", reply.body);
}

#[test]
fn wrong_keys_are_counted_per_client_behind_a_trusted_proxy() {
    let rules =
        "trusted_proxies = [\"127.0.0.1\"]\nfailed_key_limit = { requests_per_second = 0.01, burst = 1 }\n";
    let gateway = Gateway::start_with(&(rules.to_owned() + &toml()));
    let status = |address: &str| gateway.exchange(&forwarded("/up", "wrong", address)).status;
    assert_eq!([status("192.0.2.1"), status("192.0.2.1"), status("192.0.2.2")], [401, 429, 401]);
}

#[test]
fn an_expired_key_is_refused_and_a_valid_one_is_not() {
    let gateway = Gateway::start_with(&with_key_settings(&toml(), "valid_until = 2020-01-31"));
    let reply = gateway.get("/up", KEY);
    assert_eq!(reply.status, 401);
    assert!(reply.body.contains("expired"), "{}", reply.body);
    assert_eq!(gateway.get("/up", OTHER_KEY).status, 200);
    let gateway = Gateway::start_with(&with_key_settings(&toml(), "valid_until = 2999-12-31"));
    assert_eq!(gateway.get("/up", KEY).status, 200);
}

#[test]
fn a_quota_survives_restarts_and_reloads() {
    let usage = TempFile::new("");
    let file = format!("usage_file = {:?}\n", usage.0);
    let config = file + &with_key_settings(&toml(), "quota = { per_day = 3, per_month = 100 }");
    let mut gateway = Gateway::start_with(&config);
    assert_eq!([gateway.get("/up", KEY).status, gateway.get("/up", KEY).status], [200, 200]);
    // Refused requests cost nothing.
    assert_eq!(gateway.get("/nowhere", KEY).status, 404);
    gateway.reload_with(&config, "config reloaded");
    gateway.terminate();
    assert!(gateway.wait_for_exit().success());

    let gateway = Gateway::start_with(&config);
    assert_eq!(gateway.get("/up", KEY).status, 200);
    let refused = gateway.get("/up", KEY);
    assert_eq!(refused.status, 429);
    assert!(refused.body.contains("quota"), "{}", refused.body);
    let wait: u64 = refused.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=24 * 60 * 60).contains(&wait), "{wait}");
    assert_eq!(gateway.get("/up", OTHER_KEY).status, 200);
    let saved = std::fs::read_to_string(&usage.0).unwrap();
    assert!(saved.contains("[first]") && !saved.contains(KEY), "{saved}");
}

#[test]
fn used_quota_is_saved_while_the_gateway_runs() {
    let usage = TempFile::new("");
    let file = format!("usage_file = {:?}\n", usage.0);
    let gateway = Gateway::start_with(&(file + &with_key_settings(&toml(), "quota = { per_month = 100 }")));
    assert_eq!(gateway.get("/up", KEY).status, 200);
    let saved = || std::fs::read_to_string(&usage.0).unwrap();
    wait_until("the saved count", || saved().contains("requests_in_month = 1"));
}

#[test]
fn a_quota_without_a_usable_file_stops_the_start() {
    let quota = with_key_settings(&toml(), "quota = { per_day = 3 }");
    let damaged = TempFile::new("pasted-secret");
    for (config, expected) in [
        (quota.clone(), "`quota` needs a `usage_file`"),
        (format!("usage_file = {:?}\n{quota}", damaged.0), "the `usage_file` is damaged"),
        (format!("usage_file = \"/does/not/exist\"\n{quota}"), "cannot write the `usage_file`"),
    ] {
        let file = TempFile::new(&config);
        let output = gateway_command().arg(&file.0).output().unwrap();
        let message = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(message.contains(expected) && !message.contains("pasted-secret"), "{message}");
    }
}
