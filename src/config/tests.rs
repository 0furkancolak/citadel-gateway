use super::*;

const HASH: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

fn valid() -> String {
    format!(
        r#"
[rate_limit]
requests_per_second = 5
burst = 10

[[keys]]
name = "mobile"
sha256 = "{HASH}"

[[routes]]
prefix = "/users"
upstream = "http://127.0.0.1:9001"
"#
    )
}

fn error_after_replacing(from: &str, to: &str) -> String {
    let text = valid();
    assert!(text.contains(from), "fixture must contain {from}");
    parse(&text.replace(from, to)).unwrap_err()
}

#[test]
fn defaults_listen_on_loopback() {
    let config = parse(&valid()).unwrap();
    assert!(config.listen.ip().is_loopback());
    assert_eq!(config.max_body_bytes, 1024 * 1024);
    assert_eq!(config.upstream_timeout(), Duration::from_secs(10));
    assert_eq!(config.stream_idle_timeout(), Duration::from_secs(60));
    assert_eq!(config.max_connections(), 1024);
}

#[test]
fn example_config_is_valid() {
    parse(include_str!("../../gateway.example.toml")).unwrap();
}

#[test]
fn a_plain_key_in_the_hash_field_is_rejected_without_echoing_it() {
    let message = error_after_replacing(HASH, "my-secret-key");
    assert!(message.contains("SHA-256"), "{message}");
    assert!(message.starts_with("line 8, `sha256`:"), "{message}");
    assert!(!message.contains("my-secret-key"), "{message}");
}

#[test]
fn unknown_fields_are_rejected() {
    let message = error_after_replacing("burst = 10", "burst = 10\nburts = 1");
    assert!(message.starts_with("line 5: unknown field, expected"), "{message}");
}

#[test]
fn unusable_rate_limits_are_rejected() {
    for rate in ["0", "-1", "nan", "inf", "1e-300"] {
        let replacement = format!("requests_per_second = {rate}");
        error_after_replacing("requests_per_second = 5", &replacement);
    }
    error_after_replacing("burst = 10", "burst = 0");
}

#[test]
fn unusable_upstreams_are_rejected() {
    for upstream in [
        "https://127.0.0.1:9001",
        "127.0.0.1:9001",
        "http://127.0.0.1:9001/base",
        "http://127.0.0.1:9001/?q=1",
        "http://user:password@127.0.0.1:9001",
        "",
    ] {
        error_after_replacing("http://127.0.0.1:9001", upstream);
    }
}

#[test]
fn unusable_prefixes_are_rejected() {
    for prefix in ["users", "", "/a/../b", "/a?b", "/a b"] {
        error_after_replacing("\"/users\"", &format!("\"{prefix}\""));
    }
}

#[test]
fn duplicate_routes_and_keys_are_rejected() {
    let route = "[[routes]]\nprefix = \"/users/\"\nupstream = \"http://127.0.0.1:9002\"\n";
    let message = parse(&(valid() + route)).unwrap_err();
    assert!(message.contains("duplicate route prefix"), "{message}");

    let key = format!("[[keys]]\nname = \"other\"\nsha256 = \"{HASH}\"\n");
    let message = parse(&(valid() + &key)).unwrap_err();
    assert!(message.contains("duplicate key sha256"), "{message}");
}

#[test]
fn empty_key_list_is_rejected() {
    let text = "keys = []\nroutes = []\n[rate_limit]\nrequests_per_second = 1\nburst = 1\n";
    assert!(parse(text).unwrap_err().contains("`keys`"));
}

#[test]
fn zero_timeout_is_rejected() {
    parse(&format!("upstream_timeout_ms = 0\n{}", valid())).unwrap_err();
}

#[test]
fn a_key_in_the_wrong_place_is_never_echoed() {
    const SECRET: &str = "pasted-secret";
    let misplaced = [
        format!("keys = [\"{SECRET}\"]"),
        format!("keys = \"{SECRET}\""),
        format!("keys = \"{SECRET}, expected {SECRET}\""),
        format!("{SECRET} = 1"),
        format!("\"{SECRET}, expected {SECRET}\" = 1"),
        format!("{SECRET} = 1\n{SECRET} = 2"),
        format!("[{SECRET}]\n[{SECRET}]"),
        format!("keys = {SECRET}"),
        format!("keys = \"{SECRET}"),
        SECRET.to_owned(),
        format!("listen = \"{SECRET}\""),
        format!("max_body_bytes = \"{SECRET}\""),
        format!("rate_limit = {{ {SECRET} = 1 }}"),
        format!("rate_limit = {{ burst = \"{SECRET}\" }}"),
        format!("[[keys]]\nname = [\"{SECRET}\"]"),
        format!("[[keys]]\nname = \"x\"\nkey = \"{SECRET}\""),
        format!("[[routes]]\nprefix = \"{SECRET}\""),
        format!("[[routes]]\nprefix = \"/\"\nupstream = \"{SECRET}\""),
    ];
    for text in misplaced {
        let message = parse(&text).unwrap_err();
        assert!(!message.contains(SECRET), "{text}\n{message}");
        assert!(message.starts_with("line "), "{text}\n{message}");
    }
}

#[test]
fn errors_name_the_known_field_and_what_it_expects() {
    let message = parse("keys = \"oops\"").unwrap_err();
    assert_eq!(message, "line 1, `keys`: invalid type, expected a sequence");
}
