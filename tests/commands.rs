//! The commands that do not serve requests.

#[allow(dead_code, reason = "each test binary uses a different part of the helpers")]
mod support;

use std::net::TcpListener;
use std::process::Output;

use support::*;

fn run(arguments: &[&str]) -> Output {
    gateway_command().args(arguments).output().unwrap()
}

fn run_on(command: &str, config: &str) -> (Option<i32>, String) {
    let file = TempFile::new(config);
    let output = run(&[command, file.0.to_str().unwrap()]);
    let text = String::from_utf8([output.stdout, output.stderr].concat()).unwrap();
    (output.status.code(), text)
}

fn toml() -> String {
    Settings::default().to_toml("127.0.0.1:9001".parse().unwrap())
}

#[test]
fn check_accepts_a_config_whose_address_is_in_use() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (code, text) = run_on("check", &toml().replace("127.0.0.1:0", &address));
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains(&format!("listens on http://{address}")), "{text}");
    assert!(text.contains("2 keys, 2 routes") && !text.contains("warning"), "{text}");
}

#[test]
fn check_warns_about_settings_that_are_valid_but_suspicious() {
    let config =
        with_route_settings(&toml(), "maintenance = true").replace("127.0.0.1:0", "0.0.0.0:0").replace(
            "name = \"first\"",
            "name = \"first\"\nvalid_until = 2020-01-01\nallowed_prefixes = [\"/up/x\", \"/gone\"]",
        );
    let (code, text) = run_on("check", &config);
    assert_eq!(code, Some(0), "{text}");
    for expected in [
        "warning: reachable from the network, and API keys travel without TLS",
        "consider `failed_key_limit`",
        "key \"first\" has expired",
        "key \"first\" may use /gone, but no route serves it",
        "route /up is under maintenance",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
    assert!(!text.contains("/up/x"), "{text}");
}

#[test]
fn check_finds_what_would_stop_a_start_and_writes_nothing() {
    let missing = "tls = { certificate = \"none.pem\", private_key = \"none.pem\" }\n".to_owned();
    let (code, text) = run_on("check", &(missing + &toml()));
    assert_eq!(code, Some(1));
    assert!(text.contains("cannot read the `certificate` file"), "{text}");
    let (code, text) = run_on("check", "keys = \"pasted-secret\"");
    assert_eq!(code, Some(1));
    assert!(text.contains("line 1") && !text.contains("pasted-secret"), "{text}");

    let usage = std::env::temp_dir().join(format!("citadel-untouched-{}", std::process::id()));
    let (code, text) = run_on("check", &(format!("usage_file = {usage:?}\n") + &toml()));
    assert_eq!(code, Some(0), "{text}");
    assert!(!usage.exists());
}

#[test]
fn routes_shows_the_most_specific_route_first_and_no_secrets() {
    let more = r#"
[[routes]]
prefix = "/up/deep"
upstreams = ["http://a:80", { url = "https://b:443", weight = 3 }]
request_headers = { set = { Authorization = "upstream-password" } }
cache = true

[[routes]]
host = "docs.example"
prefix = "/"
respond = { status = 204 }
"#;
    let (code, text) = run_on("routes", &(toml() + more));
    assert_eq!(code, Some(0), "{text}");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        [
            "docs.example/  -> fixed reply 204",
            "/up/deep       -> http://a:80 | https://b:443 (weight 3), cached",
            "/strip         -> http://127.0.0.1:9001, without the prefix",
            "/up            -> http://127.0.0.1:9001",
        ]
    );
}

#[test]
fn a_new_key_is_shown_once_and_its_entry_works() {
    let output = String::from_utf8(run(&["new-key", "laptop"]).stdout).unwrap();
    let key = output.lines().find(|line| line.starts_with("cgw_")).unwrap();
    assert_eq!(output.matches(key).count(), 1);
    let entry = &output[output.find("[[keys]]").unwrap()..];
    assert!(entry.contains("name = \"laptop\"") && !entry.contains(key));
    let gateway = Gateway::start_with(&(Settings::default().to_toml(echo_upstream()) + "\n" + entry));
    assert_eq!(gateway.get("/up", key).status, 200);
    gateway.wait_for_output("client=laptop");
    assert!(!gateway.output().contains(key));

    let refused = run(&["new-key", "line\nbreak"]);
    assert_eq!((refused.status.code(), refused.stdout.len()), (Some(1), 0));
}

#[test]
fn monitor_explains_what_it_needs() {
    for (address, expected) in [("nonsense", "must look like"), ("127.0.0.1:1", "needs a terminal")] {
        let output = run(&["monitor", address]);
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8(output.stderr).unwrap().contains(expected));
    }
}

#[test]
fn a_command_without_its_argument_explains_the_usage() {
    for command in ["check", "routes", "new-key", "monitor"] {
        let output = run(&[command]);
        let text = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(2), "{command}: {text}");
        assert!(text.starts_with("Usage:"), "{command}: {text}");
    }
}

#[test]
fn a_reader_that_leaves_early_does_not_crash_a_command() {
    let config = TempFile::new(&toml());
    let path = config.0.to_str().unwrap();
    for arguments in [&["--help"][..], &["new-key", "name"], &["check", path], &["routes", path]] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let output = gateway_command().args(arguments).stdout(writer).output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{arguments:?}");
        assert_eq!(output.stderr, b"", "{arguments:?}");
    }
}
