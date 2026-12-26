//! Broken peers, timeouts, interruptions and shutdown.

#[allow(dead_code, reason = "each test binary uses a different part of the helpers")]
mod support;

use std::io::Write;
use std::net::TcpStream;
use std::process::Stdio;
use std::sync::mpsc;

use support::*;

/// An upstream that reads the request, sends `partial`, then stays silent. The channel
/// reports when the gateway closes the connection.
fn stalling_upstream(partial: &'static str) -> (std::net::SocketAddr, mpsc::Receiver<bool>) {
    let (closed, closed_receiver) = mpsc::channel();
    let address = upstream(move |mut stream| {
        read_request(&mut stream);
        respond(&mut stream, partial);
        let _ = closed.send(wait_for_close(&mut stream));
    });
    (address, closed_receiver)
}

fn start_request(gateway: &Gateway, request: &str) -> TcpStream {
    let mut stream = gateway.connect();
    stream.write_all(request.as_bytes()).unwrap();
    stream
}

#[test]
fn an_unreachable_upstream_gets_502() {
    let gateway = Gateway::start(Settings::default(), unused_address());
    let reply = gateway.get("/up", KEY);
    assert_eq!(reply.status, 502);
    assert_eq!(reply.header("content-type"), Some("application/json"));
    gateway.wait_for_output("upstream failed on route /up:");
}

#[test]
fn an_upstream_that_breaks_the_protocol_gets_502() {
    for answer in ["", "not http at all\r\n\r\n", "HTTP/1.1 101 Switching Protocols\r\n\r\n"] {
        let upstream = upstream(move |mut stream| {
            read_request(&mut stream);
            respond(&mut stream, answer);
        });
        let gateway = Gateway::start(Settings::default(), upstream);
        assert_eq!(gateway.get("/up", KEY).status, 502, "{answer:?}");
    }
}

#[test]
fn a_silent_upstream_gets_504_and_its_connection_is_closed() {
    let (upstream, closed) = stalling_upstream("");
    let settings = Settings { upstream_timeout_ms: 200, ..Settings::default() };
    let gateway = Gateway::start(settings, upstream);
    assert_eq!(gateway.get("/up", KEY).status, 504);
    assert!(closed.recv_timeout(PATIENCE).unwrap());
}

#[test]
fn a_client_that_stops_uploading_gets_408() {
    let settings = Settings { upstream_timeout_ms: 200, ..Settings::default() };
    let gateway = Gateway::start(settings, echo_upstream());
    let partial = get_request("/up", KEY).replace("\r\n\r\n", "\r\nContent-Length: 10\r\n\r\nabc");
    assert_eq!(gateway.exchange(&partial).status, 408);
}

#[test]
fn a_malformed_chunked_upload_gets_400() {
    let gateway = Gateway::start(Settings::default(), echo_upstream());
    let head = get_request("/up", KEY).replace("\r\n\r\n", "\r\nTransfer-Encoding: chunked\r\n\r\n");
    assert_eq!(gateway.exchange(&(head + "zz\r\nhello\r\n")).status, 400);
}

#[test]
fn malformed_and_oversized_heads_are_refused() {
    let gateway = Gateway::start(Settings::default(), echo_upstream());
    assert_eq!(gateway.exchange("complete nonsense\r\n\r\n").status, 400);
    let huge = format!("GET /up HTTP/1.1\r\nX-Big: {}\r\n\r\n", "x".repeat(256 * 1024));
    assert_eq!(gateway.exchange(&huge).status, 431);
    // The gateway survives both.
    assert_eq!(gateway.get("/up", KEY).status, 200);
}

#[test]
fn a_response_that_goes_silent_is_cut() {
    let (upstream, closed) =
        stalling_upstream("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nfirst\r\n");
    let settings = Settings { stream_idle_timeout_ms: 200, ..Settings::default() };
    let gateway = Gateway::start(settings, upstream);
    let reply = gateway.get("/up", KEY);
    // No terminating chunk, so the client can tell that the response is incomplete.
    assert_eq!(reply.body, "5\r\nfirst\r\n");
    assert!(closed.recv_timeout(PATIENCE).unwrap());
    gateway.wait_for_output("response cut short on route /up: upstream went silent");
}

#[test]
fn a_truncated_upstream_response_is_not_presented_as_complete() {
    let upstream = upstream(|mut stream| {
        read_request(&mut stream);
        respond(&mut stream, "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\npartial");
    });
    let gateway = Gateway::start(Settings::default(), upstream);
    let reply = gateway.get("/up", KEY);
    assert_eq!(reply.header("content-length"), Some("100"));
    assert_eq!(reply.body, "partial");
    gateway.wait_for_output("response cut short on route /up:");
}

#[test]
fn a_client_that_leaves_releases_the_upstream() {
    let (received, request_received) = mpsc::channel();
    let (closed, upstream_closed) = mpsc::channel();
    let upstream = upstream(move |mut stream| {
        read_request(&mut stream);
        received.send(()).unwrap();
        closed.send(wait_for_close(&mut stream)).unwrap();
    });
    let gateway = Gateway::start(Settings::default(), upstream);
    let client = start_request(&gateway, &get_request("/up", KEY));
    request_received.recv_timeout(PATIENCE).unwrap();
    drop(client);
    assert!(upstream_closed.recv_timeout(PATIENCE).unwrap());
}

#[test]
fn connections_beyond_the_limit_wait_for_a_free_slot() {
    let settings = Settings { max_connections: 1, ..Settings::default() };
    let gateway = Gateway::start(settings, echo_upstream());
    let idle = gateway.connect();
    let waiting = start_request(&gateway, &get_request("/up", KEY));
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(!gateway.output().contains("GET /up"));
    drop(idle);
    assert_eq!(Reply::read_from(waiting).status, 200);
}

#[test]
fn termination_finishes_the_running_request_and_leaves_no_process() {
    let (received, request_received) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let released = std::sync::Mutex::new(released);
    let upstream = upstream(move |mut stream| {
        read_request(&mut stream);
        received.send(()).unwrap();
        released.lock().unwrap().recv_timeout(PATIENCE).unwrap();
        respond_ok(&mut stream, "finished");
    });
    let mut gateway = Gateway::start(Settings::default(), upstream);
    let client = start_request(&gateway, &get_request("/up", KEY));
    request_received.recv_timeout(PATIENCE).unwrap();

    gateway.terminate();
    gateway.wait_for_output("shutting down");
    assert!(TcpStream::connect(gateway.address).is_err(), "new connections must be refused");
    release.send(()).unwrap();

    assert_eq!(Reply::read_from(client).body, "finished");
    assert!(gateway.wait_for_exit().success());
}

#[test]
fn termination_does_not_wait_forever_for_a_stuck_request() {
    let (upstream, closed) = stalling_upstream("HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n");
    let settings = Settings { shutdown_timeout_ms: 200, ..Settings::default() };
    let mut gateway = Gateway::start(settings, upstream);
    let _client = start_request(&gateway, &get_request("/up", KEY));
    gateway.wait_for_output("200 GET /up");
    gateway.terminate();
    assert!(gateway.wait_for_exit().success());
    gateway.wait_for_output("did not finish in time");
    assert!(closed.recv_timeout(PATIENCE).unwrap());
}

#[test]
fn a_bad_config_stops_the_start_with_an_explanation() {
    let config = TempFile::new("listen = 5");
    let output = gateway_command().arg(&config.0).output().unwrap();
    assert!(!output.status.success());
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(message.contains("invalid config") && message.contains("line 1"), "{message}");

    let missing = gateway_command().arg("/nonexistent/gateway.toml").output().unwrap();
    assert!(!missing.status.success());
    assert!(String::from_utf8(missing.stderr).unwrap().contains("cannot read"));
}

#[test]
fn hash_key_prints_the_digest_but_never_the_key() {
    let mut process =
        gateway_command().arg("hash-key").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    process.stdin.take().unwrap().write_all(format!("{KEY}\n").as_bytes()).unwrap();
    let output = process.wait_with_output().unwrap();
    assert!(output.status.success());
    let digest = String::from_utf8(output.stdout).unwrap();
    assert_eq!(digest.trim().len(), 64);
    assert!(!digest.contains(KEY));
}

#[test]
fn an_upload_that_stalls_after_an_early_response_frees_its_slot() {
    let chunked = "Transfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n";
    let sized = "Content-Length: 100\r\n\r\nhello";
    for framing in [chunked, sized] {
        // Answers from the head alone and keeps its side open.
        let upstream = upstream(|mut stream| {
            read_head(&mut stream);
            respond(&mut stream, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
            wait_for_close(&mut stream);
        });
        let settings = Settings {
            max_connections: 1,
            upstream_timeout_ms: 300,
            stream_idle_timeout_ms: 300,
            ..Settings::default()
        };
        let gateway = Gateway::start(settings, upstream);
        let request = get_request("/up", KEY).replace("Connection: close\r\n\r\n", framing);
        let _stalled = start_request(&gateway, &request);
        gateway.wait_for_output("200 GET /up client=first");
        assert_eq!(gateway.get("/up", OTHER_KEY).status, 200, "{framing}");
    }
}

#[test]
fn a_client_that_stops_reading_is_dropped() {
    let (cut, upstream_cut) = mpsc::channel();
    let upstream = upstream(move |mut stream| {
        read_request(&mut stream);
        respond(&mut stream, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
        while stream.write_all(&[b'x'; 64 * 1024]).is_ok() {}
        cut.send(()).unwrap();
    });
    let settings = Settings { upstream_timeout_ms: 300, stream_idle_timeout_ms: 300, ..Settings::default() };
    let gateway = Gateway::start(settings, upstream);
    let _idle_reader = start_request(&gateway, &get_request("/up", KEY));
    upstream_cut.recv_timeout(PATIENCE).unwrap();
}

#[test]
fn a_head_just_above_the_limit_gets_431_even_if_the_client_stops_sending() {
    let gateway = Gateway::start(Settings::default(), echo_upstream());
    for _ in 0..5 {
        let padding = format!("Connection: close\r\nX-Big: {}\r\n\r\n", "x".repeat(100 * 1024));
        let request = get_request("/up", KEY).replace("Connection: close\r\n\r\n", &padding);
        let stream = start_request(&gateway, &request);
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        assert_eq!(Reply::read_from(stream).status, 431);
    }
}

#[cfg(unix)]
const STOP_REQUESTS: [fn(&Gateway); 2] = [|gateway| gateway.signal("-INT"), Gateway::terminate];
#[cfg(windows)]
const STOP_REQUESTS: [fn(&Gateway); 1] = [Gateway::terminate];

#[test]
fn a_second_signal_skips_the_wait_for_running_requests() {
    for stop_again in STOP_REQUESTS {
        let (upstream, _closed) = stalling_upstream("HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n");
        let mut gateway = Gateway::start(Settings::default(), upstream);
        let _client = start_request(&gateway, &get_request("/up", KEY));
        gateway.wait_for_output("200 GET /up");
        STOP_REQUESTS[0](&gateway);
        gateway.wait_for_output("shutting down");
        stop_again(&gateway);
        assert!(gateway.wait_for_exit().success());
        gateway.wait_for_output("second signal");
    }
}

#[test]
fn a_taken_address_is_named_in_the_error() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = taken.local_addr().unwrap().to_string();
    let example = include_str!("../gateway.example.toml")
        .replace("127.0.0.1:8080", &address)
        .replace("127.0.0.1:9464", "127.0.0.1:0");
    let config = TempFile::new(&example);
    let output = gateway_command().arg(&config.0).output().unwrap();
    assert!(!output.status.success());
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(message.contains(&format!("cannot listen on {address}")), "{message}");
}

#[test]
fn usage_errors_exit_with_2_and_other_failures_with_1() {
    for arguments in [&[][..], &["--unknown"], &["a.toml", "b.toml"], &["--version", "extra"]] {
        let output = gateway_command().args(arguments).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert!(String::from_utf8(output.stderr).unwrap().contains("Usage:"), "{arguments:?}");
    }
    let missing_file = gateway_command().arg("/nonexistent/gateway.toml").output().unwrap();
    assert_eq!(missing_file.status.code(), Some(1));
}

#[test]
fn the_version_is_printed() {
    let expected = format!("citadel-gateway {}\n", env!("CARGO_PKG_VERSION"));
    for flag in ["--version", "-V"] {
        let output = gateway_command().arg(flag).output().unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
    }
}
