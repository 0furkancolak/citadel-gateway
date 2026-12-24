//! Bodies, headers and streaming between the client and the upstream.

#[allow(dead_code, reason = "each test binary uses a different part of the helpers")]
mod support;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc;

use support::*;

fn post_head(extra_headers: &str) -> String {
    format!(
        "POST /up HTTP/1.1\r\nHost: gateway\r\nX-API-Key: {KEY}\r\nConnection: close\r\n{extra_headers}\r\n"
    )
}

fn read_exactly(stream: &mut TcpStream, expected: &str) {
    let mut buffer = vec![0; expected.len()];
    stream.read_exact(&mut buffer).unwrap();
    assert_eq!(String::from_utf8(buffer).unwrap(), expected);
}

#[test]
fn hop_by_hop_headers_and_the_key_stop_at_the_gateway() {
    let gateway = Gateway::start(Settings::default(), echo_upstream());
    let request = format!(
        "GET /up HTTP/1.1\r\nHost: gateway\r\nX-API-Key: {KEY}\r\nConnection: close, X-Hop\r\n\
         X-Hop: 1\r\nTE: trailers\r\nUpgrade: websocket\r\nAuthorization: Bearer app\r\n\
         X-Forwarded-For: 10.1.1.1\r\n\r\n"
    );
    let seen = gateway.exchange(&request).body.to_lowercase();
    for absent in ["x-api-key", "x-hop", "\r\nte:", "upgrade", KEY] {
        assert!(!seen.contains(absent), "{absent} leaked in {seen}");
    }
    assert!(seen.contains("authorization: bearer app"), "{seen}");
    assert!(seen.contains("x-forwarded-for: 10.1.1.1\r\nx-forwarded-for: 127.0.0.1"), "{seen}");
    assert!(seen.contains("host: 127.0.0.1:"), "{seen}");
}

#[test]
fn hop_by_hop_response_headers_are_removed() {
    let upstream = upstream(|mut stream| {
        read_request(&mut stream);
        respond(
            &mut stream,
            "HTTP/1.1 201 Created\r\nConnection: close, X-Hop\r\nX-Hop: 1\r\nKeep-Alive: timeout=9\r\n\
             X-Kept: yes\r\nContent-Length: 2\r\n\r\nok",
        );
    });
    let gateway = Gateway::start(Settings::default(), upstream);
    let reply = gateway.get("/up", KEY);
    assert_eq!((reply.status, reply.body.as_str()), (201, "ok"));
    assert_eq!(reply.header("x-kept"), Some("yes"));
    assert_eq!(reply.header("x-hop"), None);
    assert_eq!(reply.header("keep-alive"), None);
}

#[test]
fn sized_and_chunked_uploads_arrive_intact() {
    let gateway = Gateway::start(Settings::default(), echo_upstream());
    let sized = gateway.exchange(&(post_head("Content-Length: 5\r\n") + "hello"));
    assert!(sized.body.ends_with("\r\n\r\nhello"), "{}", sized.body);

    let chunked = post_head("Transfer-Encoding: chunked\r\n") + "5\r\nhello\r\n0\r\n\r\n";
    let chunked = gateway.exchange(&chunked);
    assert!(chunked.body.contains("transfer-encoding: chunked"), "{}", chunked.body);
    assert!(chunked.body.ends_with("5\r\nhello\r\n0\r\n\r\n"), "{}", chunked.body);
}

#[test]
fn a_chunked_body_is_not_dropped_from_a_get_request() {
    let gateway = Gateway::start(Settings::default(), echo_upstream());
    let head = post_head("Transfer-Encoding: chunked\r\n").replacen("POST", "GET", 1);
    let reply = gateway.exchange(&(head + "5\r\nhello\r\n0\r\n\r\n"));
    assert!(reply.body.ends_with("5\r\nhello\r\n0\r\n\r\n"), "{}", reply.body);
}

#[test]
fn a_body_at_the_limit_passes_and_one_byte_more_gets_413() {
    let gateway = Gateway::start(Settings::default(), echo_upstream());
    let at_limit = post_head("Content-Length: 1024\r\n") + &"x".repeat(1024);
    assert_eq!(gateway.exchange(&at_limit).status, 200);
    let above_limit = post_head("Content-Length: 1025\r\n") + &"x".repeat(1025);
    assert_eq!(gateway.exchange(&above_limit).status, 413);
}

#[test]
fn a_chunked_body_is_cut_at_the_limit() {
    let gateway = Gateway::start(Settings::default(), echo_upstream());
    let chunk = format!("400\r\n{}\r\n", "x".repeat(1024));
    let request = post_head("Transfer-Encoding: chunked\r\n") + &chunk.repeat(2) + "0\r\n\r\n";
    assert_eq!(gateway.exchange(&request).status, 413);
}

#[test]
fn a_refused_large_upload_still_receives_its_answer() {
    const UPLOAD_BYTES: usize = 8 * 1024 * 1024;
    let gateway = Gateway::start(Settings::default(), echo_upstream());
    let mut stream = gateway.connect();
    let head = post_head(&format!("Content-Length: {UPLOAD_BYTES}\r\n"));
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(&vec![b'x'; UPLOAD_BYTES]).expect("the gateway must not reset the upload");
    assert_eq!(Reply::read_from(stream).status, 413);
}

#[test]
fn response_chunks_are_delivered_before_the_response_ends() {
    let (release, released) = mpsc::channel::<()>();
    let released = std::sync::Mutex::new(released);
    let upstream = upstream(move |mut stream| {
        read_request(&mut stream);
        respond(&mut stream, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nfirst\r\n");
        // The second chunk leaves only after the client has seen the first.
        released.lock().unwrap().recv_timeout(PATIENCE).unwrap();
        respond(&mut stream, "4\r\nlast\r\n0\r\n\r\n");
    });
    let gateway = Gateway::start(Settings::default(), upstream);
    let mut stream = gateway.connect();
    stream.write_all(get_request("/up", KEY).as_bytes()).unwrap();
    read_head(&mut stream);
    read_exactly(&mut stream, "5\r\nfirst\r\n");
    release.send(()).unwrap();
    read_exactly(&mut stream, "4\r\nlast\r\n0\r\n\r\n");
}

#[test]
fn request_chunks_are_delivered_before_the_request_ends() {
    let (seen, first_chunk_seen) = mpsc::channel::<()>();
    let upstream = upstream(move |mut stream| {
        let mut received = Vec::new();
        while !received.ends_with(b"first\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            received.push(byte[0]);
        }
        seen.send(()).unwrap();
        read_exactly(&mut stream, "4\r\nlast\r\n0\r\n\r\n");
        respond_ok(&mut stream, "done");
    });
    let gateway = Gateway::start(Settings::default(), upstream);
    let mut stream = gateway.connect();
    let start = post_head("Transfer-Encoding: chunked\r\n") + "5\r\nfirst\r\n";
    stream.write_all(start.as_bytes()).unwrap();
    first_chunk_seen.recv_timeout(PATIENCE).unwrap();
    stream.write_all(b"4\r\nlast\r\n0\r\n\r\n").unwrap();
    assert_eq!(Reply::read_from(stream).body, "done");
}

#[test]
fn head_keeps_the_length_without_a_body() {
    let upstream = upstream(|mut stream| {
        read_request(&mut stream);
        respond(&mut stream, "HTTP/1.1 200 OK\r\nContent-Length: 42\r\n\r\n");
    });
    let gateway = Gateway::start(Settings::default(), upstream);
    let reply = gateway.exchange(&get_request("/up", KEY).replacen("GET", "HEAD", 1));
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("content-length"), Some("42"));
    assert_eq!(reply.body, "");
}

#[test]
fn several_requests_share_one_client_connection() {
    let gateway = Gateway::start(Settings::default(), echo_upstream());
    let mut stream = gateway.connect();
    let request = get_request("/up", KEY).replace("Connection: close\r\n", "");
    for _ in 0..3 {
        stream.write_all(request.as_bytes()).unwrap();
        let head = read_head(&mut stream);
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        let length: usize = header(&head, "content-length").unwrap().parse().unwrap();
        stream.read_exact(&mut vec![0; length]).unwrap();
    }
}

#[test]
fn redirects_get_the_stripped_prefix_back() {
    for (location, stripped, kept) in [
        ("/dir/?a=/b", "/strip/dir/?a=/b", "/dir/?a=/b"),
        ("/", "/strip/", "/"),
        ("//other.example/x", "//other.example/x", "//other.example/x"),
        ("https://other.example/x", "https://other.example/x", "https://other.example/x"),
        ("dir/", "dir/", "dir/"),
    ] {
        let upstream = upstream(move |mut stream| {
            read_request(&mut stream);
            let head = format!("HTTP/1.1 301 Moved Permanently\r\nLocation: {location}\r\n");
            respond(&mut stream, &(head + "Connection: close\r\nContent-Length: 0\r\n\r\n"));
        });
        let gateway = Gateway::start(Settings::default(), upstream);
        assert_eq!(gateway.get("/strip/dir", KEY).header("location"), Some(stripped));
        assert_eq!(gateway.get("/up/dir", KEY).header("location"), Some(kept));
    }
}
