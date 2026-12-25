//! WebSocket upgrades. The gateway does not look inside, so plain bytes stand in for frames.

#[allow(dead_code, reason = "each test binary uses a different part of the helpers")]
mod support;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc;

use support::*;

const SWITCH: &str = "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
                      Sec-WebSocket-Accept: accepted\r\n\r\n";

fn start(settings: Settings, upstream: SocketAddr) -> Gateway {
    let route = "prefix = \"/up\"\n";
    let config = settings.to_toml(upstream).replace(route, &format!("{route}websocket = true\n"));
    Gateway::start_with(&config)
}

fn handshake(path: &str, key: &str, protocol: &str) -> String {
    format!(
        "GET {path} HTTP/1.1\r\nHost: gateway\r\nX-API-Key: {key}\r\nConnection: keep-alive, Upgrade\r\n\
         Upgrade: {protocol}\r\nSec-WebSocket-Key: nonce\r\nSec-WebSocket-Version: 13\r\n\r\n"
    )
}

/// Greets in the same packet as the switch, then repeats every byte it receives.
fn chatty_upstream() -> SocketAddr {
    upstream(|mut stream| {
        let head = read_head(&mut stream).to_lowercase();
        assert!(
            head.contains("connection: upgrade\r\n") && head.contains("upgrade: websocket\r\n"),
            "{head}"
        );
        assert!(head.contains("sec-websocket-key: nonce") && !head.contains("x-api-key"), "{head}");
        respond(&mut stream, &(SWITCH.to_owned() + "hello"));
        let mut buffer = [0; 1024];
        while let Ok(count @ 1..) = stream.read(&mut buffer) {
            stream.write_all(&buffer[..count]).unwrap();
        }
    })
}

fn open_socket(gateway: &Gateway) -> TcpStream {
    let mut stream = gateway.connect();
    stream.write_all(handshake("/up/chat", KEY, "WebSocket").as_bytes()).unwrap();
    let head = read_head(&mut stream).to_lowercase();
    assert!(head.starts_with("http/1.1 101 "), "{head}");
    stream
}

fn expect(stream: &mut TcpStream, expected: &str) {
    let mut buffer = vec![0; expected.len()];
    stream.read_exact(&mut buffer).unwrap();
    assert_eq!(String::from_utf8(buffer).unwrap(), expected);
}

fn exchange_closing(gateway: &Gateway, request: &str) -> Reply {
    gateway.exchange(&request.replace("keep-alive, Upgrade", "close, Upgrade"))
}

#[test]
fn bytes_flow_both_ways_after_the_handshake() {
    let gateway = start(Settings::default(), chatty_upstream());
    let mut stream = gateway.connect();
    stream.write_all(handshake("/up", KEY, "websocket").as_bytes()).unwrap();
    let head = read_head(&mut stream);
    assert!(head.starts_with("HTTP/1.1 101 "), "{head}");
    assert_eq!(header(&head, "upgrade"), Some("websocket"));
    assert!(header(&head, "connection").unwrap().eq_ignore_ascii_case("upgrade"));
    assert_eq!(header(&head, "sec-websocket-accept"), Some("accepted"));
    expect(&mut stream, "hello");
    // More than the request body limit, which does not apply to a tunnel.
    let message = "ping".repeat(1000);
    stream.write_all(message.as_bytes()).unwrap();
    expect(&mut stream, &message);
    gateway.wait_for_output("101 GET /up client=first");
}

#[test]
fn a_handshake_needs_a_valid_key() {
    let gateway = start(Settings::default(), upstream(|_| panic!("the upstream must not be contacted")));
    assert_eq!(exchange_closing(&gateway, &handshake("/up", "wrong", "websocket")).status, 401);
}

#[test]
fn a_refused_handshake_is_an_ordinary_response() {
    let upstream = upstream(|mut stream| {
        read_head(&mut stream);
        respond(&mut stream, "HTTP/1.1 403 Forbidden\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno");
    });
    let gateway = start(Settings::default(), upstream);
    let reply = exchange_closing(&gateway, &handshake("/up", KEY, "websocket"));
    assert_eq!((reply.status, reply.body.as_str()), (403, "no"));
}

#[test]
fn only_websocket_on_configured_routes_is_upgraded() {
    let gateway = start(Settings::default(), echo_upstream());
    for (path, protocol) in [("/strip", "websocket"), ("/up", "h2c")] {
        let reply = exchange_closing(&gateway, &handshake(path, KEY, protocol));
        assert_eq!(reply.status, 200, "{path} {protocol}");
        assert!(!reply.body.to_lowercase().contains("upgrade"), "{}", reply.body);
    }
}

#[test]
fn a_switch_nobody_asked_for_gets_502() {
    let switching = |protocol: &'static str| {
        upstream(move |mut stream| {
            read_head(&mut stream);
            respond(&mut stream, &SWITCH.replace("websocket", protocol));
        })
    };
    let gateway = start(Settings::default(), switching("websocket"));
    assert_eq!(gateway.get("/up", KEY).status, 502);
    let gateway = start(Settings::default(), switching("other"));
    assert_eq!(exchange_closing(&gateway, &handshake("/up", KEY, "websocket")).status, 502);
}

#[test]
fn either_side_leaving_ends_the_tunnel() {
    let (closed, upstream_closed) = mpsc::channel();
    let waiting = upstream(move |mut stream| {
        read_head(&mut stream);
        respond(&mut stream, SWITCH);
        closed.send(wait_for_close(&mut stream)).unwrap();
    });
    let gateway = start(Settings::default(), waiting);
    drop(open_socket(&gateway));
    assert!(upstream_closed.recv_timeout(PATIENCE).unwrap());

    let leaving = upstream(|mut stream| {
        read_head(&mut stream);
        respond(&mut stream, &(SWITCH.to_owned() + "bye"));
    });
    let gateway = start(Settings::default(), leaving);
    let mut stream = open_socket(&gateway);
    expect(&mut stream, "bye");
    assert!(wait_for_close(&mut stream));
}

#[test]
fn a_silent_tunnel_is_closed_and_gives_its_slot_back() {
    let settings = Settings {
        max_connections: 1,
        upstream_timeout_ms: 500,
        stream_idle_timeout_ms: 500,
        ..Settings::default()
    };
    let gateway = start(settings, chatty_upstream());
    let mut silent = open_socket(&gateway);
    expect(&mut silent, "hello");
    let mut waiting = gateway.connect();
    waiting.write_all(handshake("/up", KEY, "websocket").as_bytes()).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(gateway.output().matches("101 GET").count(), 1, "the tunnel must occupy its slot");
    assert!(read_head(&mut waiting).starts_with("HTTP/1.1 101 "));
    assert!(wait_for_close(&mut silent));
}

#[test]
fn an_open_tunnel_does_not_delay_the_shutdown() {
    let mut gateway = start(Settings::default(), chatty_upstream());
    let mut stream = open_socket(&gateway);
    expect(&mut stream, "hello");
    gateway.terminate();
    assert!(gateway.wait_for_exit().success());
    assert!(!gateway.output().contains("did not finish in time"));
    assert!(wait_for_close(&mut stream));
}
