//! Rereading the config on SIGHUP, or on Windows when its file changes.

#[allow(dead_code, reason = "each test binary uses a different part of the helpers")]
mod support;

use std::io::{Read, Write};
use std::sync::{Mutex, mpsc};

use support::*;

const RELOADED: &str = "config reloaded";
const REFUSED: &str = "config not reloaded, the old one stays active";

#[test]
fn an_open_connection_sees_the_new_routes() {
    let config = Settings::default().to_toml(echo_upstream());
    let gateway = Gateway::start_with(&config);
    let mut stream = gateway.connect();
    let mut status_of = |path: &str| {
        let request = get_request(path, KEY).replace("Connection: close\r\n", "");
        stream.write_all(request.as_bytes()).unwrap();
        let head = read_head(&mut stream);
        let length: usize = header(&head, "content-length").unwrap().parse().unwrap();
        stream.read_exact(&mut vec![0; length]).unwrap();
        head.split(' ').nth(1).unwrap().to_owned()
    };
    assert_eq!(status_of("/new"), "404");
    gateway.reload_with(&config.replace("\"/up\"", "\"/new\""), RELOADED);
    assert_eq!(status_of("/new"), "200");
    assert_eq!(status_of("/up"), "404");
}

#[test]
fn a_removed_key_stops_working() {
    let config = Settings::default().to_toml(echo_upstream());
    let gateway = Gateway::start_with(&config);
    assert_eq!(gateway.get("/up", OTHER_KEY).status, 200);
    let start = config.rfind("[[keys]]").unwrap();
    let end = config.find("[[routes]]").unwrap();
    gateway.reload_with(&(config[..start].to_owned() + &config[end..]), RELOADED);
    assert_eq!(gateway.get("/up", OTHER_KEY).status, 401);
    assert_eq!(gateway.get("/up", KEY).status, 200);
}

#[test]
fn a_broken_config_leaves_the_old_one_active() {
    let config = Settings::default().to_toml(echo_upstream());
    let gateway = Gateway::start_with(&config);
    gateway.reload_with("keys = \"pasted-secret\"", REFUSED);
    assert_eq!(gateway.get("/up", KEY).status, 200);
    assert!(!gateway.output().contains("pasted-secret"));
    gateway.reload_with(&config, RELOADED);
    assert_eq!(gateway.get("/up", KEY).status, 200);
}

#[test]
fn rate_limits_are_not_reset() {
    let config = Settings { burst: 2, ..Settings::default() }.to_toml(echo_upstream());
    let guard = "failed_key_limit = { requests_per_second = 0.01, burst = 1 }\n";
    let config = guard.to_owned() + &config;
    let gateway = Gateway::start_with(&config);
    for expected in [200, 200, 429] {
        assert_eq!(gateway.get("/up", KEY).status, expected);
    }
    gateway.reload_with(&config, RELOADED);
    assert_eq!(gateway.get("/up", KEY).status, 429);
    // A larger burst grants more room later, not a fresh start now.
    gateway.reload_with(&config.replace("burst = 2", "burst = 50"), RELOADED);
    assert_eq!(gateway.get("/up", KEY).status, 429);

    assert_eq!(gateway.get("/up", "wrong").status, 401);
    gateway.reload_with(&config, RELOADED);
    assert_eq!(gateway.get("/up", "wrong").status, 429);
}

#[test]
fn a_running_response_is_not_interrupted() {
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let upstream = upstream(move |mut stream| {
        read_request(&mut stream);
        respond(&mut stream, "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nfirst");
        released.lock().unwrap().recv_timeout(PATIENCE).unwrap();
        respond(&mut stream, "last");
    });
    let config = Settings::default().to_toml(upstream);
    let gateway = Gateway::start_with(&config);
    let mut stream = gateway.connect();
    stream.write_all(get_request("/up", KEY).as_bytes()).unwrap();
    gateway.wait_for_output("200 GET /up");
    gateway.reload_with(&config.replace("\"/up\"", "\"/elsewhere\""), RELOADED);
    release.send(()).unwrap();
    assert_eq!(Reply::read_from(stream).body, "firstlast");
}

#[test]
fn settings_that_need_a_restart_are_reported() {
    let config = Settings::default().to_toml(echo_upstream());
    let gateway = Gateway::start_with(&config);
    let changed = config.replace("listen = \"127.0.0.1:0\"", "listen = \"127.0.0.1:1\"");
    gateway.reload_with(&changed, RELOADED);
    gateway.wait_for_output("`listen` and `max_connections` change only after a restart");
    assert_eq!(gateway.get("/up", KEY).status, 200);
}

#[test]
fn a_watched_config_is_reread_when_its_file_changes() {
    let config = "watch_config = true\n".to_owned() + &Settings::default().to_toml(echo_upstream());
    let gateway = Gateway::start_with(&config);
    gateway.rewrite_config(&config.replace("\"/up\"", "\"/new\""));
    gateway.wait_for_output(RELOADED);
    assert_eq!(gateway.get("/new", KEY).status, 200);
    gateway.rewrite_config("broken");
    gateway.wait_for_output(REFUSED);
    assert_eq!(gateway.get("/new", KEY).status, 200);
}
