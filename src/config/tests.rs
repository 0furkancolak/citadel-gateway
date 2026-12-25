use super::*;
use crate::cors::{CREDENTIALS_RULE, ORIGIN_RULE};
use crate::routes::TARGET_RULE;
use crate::targets::UPSTREAM_RULE;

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
    assert_eq!(config.limits().max_body_bytes, 1024 * 1024);
    assert_eq!(config.limits().upstream_timeout, Duration::from_secs(10));
    assert_eq!(config.limits().stream_idle_timeout, Duration::from_secs(60));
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
        "ftp://127.0.0.1:9001",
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
    assert_eq!(message, "line 1, `keys`: invalid type, expected a list of `[[...]]` sections");
}

#[test]
fn upstream_ports_that_cannot_be_used_are_rejected() {
    for host in ["127.0.0.1:90001", "127.0.0.1:0", "127.0.0.1:", "[::1]:90001", ":80", "[::1]:"] {
        let message = error_after_replacing("127.0.0.1:9001", host);
        assert!(message.contains("`upstream`"), "{host}: {message}");
    }
    for host in ["example.internal", "[::1]", "[::1]:9001", "127.0.0.1:65535"] {
        parse(&valid().replace("127.0.0.1:9001", host)).unwrap();
    }
}

#[test]
fn a_missing_section_does_not_blame_another_field() {
    let message = parse("listen = \"127.0.0.1:1\"").unwrap_err();
    assert_eq!(message, "missing field `rate_limit`");
    let message = parse("# note\n\nlisten = \"127.0.0.1:1\"").unwrap_err();
    assert_eq!(message, "missing field `rate_limit`");
}

#[test]
fn a_field_missing_inside_a_section_points_at_that_section() {
    let message = parse("listen = \"127.0.0.1:1\"\nrate_limit = { burst = 1 }").unwrap_err();
    assert_eq!(message, "line 2, `rate_limit`: missing field `requests_per_second`");
    let message = error_after_replacing("name = \"mobile\"\n", "");
    assert_eq!(message, "line 6: missing field `name`");
}

#[test]
fn a_host_name_in_listen_is_explained() {
    let message = parse("listen = \"localhost:8080\"").unwrap_err();
    assert!(message.starts_with("line 1, `listen`: "), "{message}");
    assert!(message.contains("IP address and port"), "{message}");
    assert!(!message.contains("localhost"), "{message}");
}

#[test]
fn expectations_are_written_for_people_not_as_rust_types() {
    let limit = "rate_limit = { requests_per_second = 1, burst = 1 }\n";
    let cases = [
        ("listen = 5".to_owned(), "text in quotes"),
        ("max_connections = 0".to_owned(), "a whole number from 1 to 4294967295"),
        ("max_connections = 5000000000".to_owned(), "a whole number from 1 to 4294967295"),
        ("max_body_bytes = -1".to_owned(), "a whole number of at least 0"),
        ("upstream_timeout_ms = 0".to_owned(), "a whole number of at least 1"),
        ("rate_limit = 5".to_owned(), "a section with named fields"),
        ("rate_limit = []".to_owned(), "a section with named fields"),
        ("rate_limit = { requests_per_second = \"x\" }".to_owned(), "a number"),
        (format!("{limit}keys = 5"), "a list of `[[...]]` sections"),
        (format!("{limit}keys = [5]"), "a section with named fields"),
        (format!("{limit}keys = []\nroutes = [{{ strip_prefix = 5 }}]"), "true or false"),
    ];
    for (text, expected) in cases {
        let message = parse(&text).unwrap_err();
        assert!(message.ends_with(&format!(", expected {expected}")), "{text}\n{message}");
    }
}

#[test]
fn an_empty_permission_list_is_refused_instead_of_guessed() {
    let message = error_after_replacing("name = \"mobile\"", "name = \"mobile\"\nallowed_prefixes = []");
    assert!(message.contains("`allowed_prefixes`"), "{message}");
}

#[test]
fn guards_have_backward_compatible_defaults() {
    let config = parse(&valid()).unwrap();
    assert!(config.health_check);
    assert!(config.failed_key_limit.is_none());
    assert!(config.keys[0].allowed_prefixes.is_none());
}

#[test]
fn a_route_needs_exactly_one_kind_of_upstream_setting() {
    let single = "upstream = \"http://127.0.0.1:9001\"";
    let list = "upstreams = [\"http://127.0.0.1:9001\", \"http://127.0.0.1:9002\"]";
    parse(&valid().replace(single, list)).unwrap();
    for broken in [String::new(), "upstreams = []".to_owned(), format!("{single}\n{list}")] {
        let message = error_after_replacing(single, &broken);
        assert!(message.contains(TARGET_RULE), "{message}");
    }
    let message = error_after_replacing(single, "upstreams = [\"http://127.0.0.1:0\"]");
    assert!(message.contains(UPSTREAM_RULE), "{message}");
}

#[test]
fn cors_mistakes_are_explained() {
    let prefix = "prefix = \"/users\"";
    let with_cors = |policy: &str| parse(&valid().replace(prefix, &format!("{prefix}\ncors = {policy}")));
    with_cors("{ allowed_origins = [\"https://app.example\"], allow_credentials = true }").unwrap();
    let message = with_cors("{ allowed_origins = [\"*\"], allow_credentials = true }").unwrap_err();
    assert!(message.contains(CREDENTIALS_RULE), "{message}");
    let message = with_cors("{ allowed_origins = [\"app.example\"] }").unwrap_err();
    assert!(message.contains(ORIGIN_RULE) && !message.contains("\"app.example"), "{message}");
}

#[test]
fn the_same_prefix_may_be_used_once_per_host() {
    let route = |host: &str| {
        format!("[[routes]]\nhost = \"{host}\"\nprefix = \"/users\"\nrespond = {{ status = 200 }}\n")
    };
    parse(&(valid() + &route("a.example") + &route("b.example"))).unwrap();
    let message = parse(&(valid() + &route("a.example") + &route("A.example"))).unwrap_err();
    assert!(message.contains("duplicate route prefix"), "{message}");
}

#[test]
fn header_values_are_never_echoed() {
    let prefix = "prefix = \"/users\"";
    for rules in [
        "{ set = { Host = \"SECRET\" } }",
        "{ set = { X-A = \"SECRET\\n\" } }",
        "{ set = { X-A = [\"SECRET\"] } }",
        "{ remove = [\"SECRET \"] }",
    ] {
        let message = error_after_replacing(prefix, &format!("{prefix}\nrequest_headers = {rules}"));
        assert!(!message.contains("SECRET"), "{message}");
        assert!(message.starts_with("line 12, `request_headers`"), "{message}");
    }
}

#[test]
fn mistakes_in_target_settings_are_explained() {
    let single = "upstream = \"http://127.0.0.1:9001\"";
    let weighted =
        |weight: &str| format!("upstreams = [{{ url = \"http://127.0.0.1:1\", weight = {weight} }}]");
    parse(&valid().replace(single, &weighted("100"))).unwrap();
    for (settings, expected) in [
        (weighted("0"), "weight must be"),
        (weighted("101"), "weight must be"),
        ("upstreams = [5]".to_owned(), "an upstream is either"),
        (format!("{single}\nretries = 6"), "retries must be"),
        (format!("{single}\nhealth_path = \"health\""), "`health_path` must start"),
        (format!("{single}\nhealth_threshold = 2"), "need it"),
        (format!("{single}\nrespond = {{ status = 200 }}"), "exactly one of"),
        ("respond = { status = 99 }".to_owned(), "respond needs a status"),
    ] {
        let message = error_after_replacing(single, &settings);
        assert!(message.contains(expected), "{settings}: {message}");
    }
}
