//! The response cache as seen by clients and by the upstream.

#[allow(dead_code, reason = "each test binary uses a different part of the helpers")]
mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use support::*;

/// Numbers its answers and adds the given headers.
fn counting_upstream(headers: &'static str) -> (std::net::SocketAddr, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let counter = count.clone();
    let address = upstream(move |mut stream| {
        if read_request(&mut stream).is_empty() {
            return;
        }
        let number = counter.fetch_add(1, Ordering::SeqCst) + 1;
        let body = format!("answer {number}");
        let length = body.len();
        respond(
            &mut stream,
            &format!(
                "HTTP/1.1 200 OK\r\n{headers}Content-Length: {length}\r\nConnection: close\r\n\r\n{body}"
            ),
        );
    });
    (address, count)
}

fn caching_gateway(upstream: std::net::SocketAddr) -> Gateway {
    Gateway::start_with(&with_route_settings(&Settings::default().to_toml(upstream), "cache = true"))
}

fn get_with(gateway: &Gateway, path: &str, header: &str) -> Reply {
    gateway.exchange(
        &get_request(path, KEY).replace("Host: gateway\r\n", &format!("Host: gateway\r\n{header}\r\n")),
    )
}

#[test]
fn a_fresh_answer_is_reused_by_the_same_key_only() {
    let (upstream, _) = counting_upstream("Cache-Control: max-age=60\r\nX-Kept: yes\r\n");
    let gateway = caching_gateway(upstream);
    let first = gateway.get("/up/a?q=1", KEY);
    assert_eq!((first.body.as_str(), first.header("age")), ("answer 1", None));
    let second = gateway.get("/up/a?q=1", KEY);
    assert_eq!((second.status, second.body.as_str()), (200, "answer 1"));
    assert_eq!((second.header("x-kept"), second.header("content-length")), (Some("yes"), Some("8")));
    assert!(second.header("age").is_some());
    assert_ne!(first.header("x-request-id"), second.header("x-request-id"));

    assert_eq!(gateway.get("/up/a?q=1", OTHER_KEY).body, "answer 2");
    assert_eq!(gateway.get("/up/a?q=2", KEY).body, "answer 3");
    assert_eq!(gateway.get("/up/a?q=1", KEY).body, "answer 1");
    // Without a valid key a stored answer is as unreachable as the upstream.
    assert_eq!(gateway.get("/up/a?q=1", "wrong").status, 401);
}

#[test]
fn answers_that_must_not_be_shared_are_never_stored() {
    for headers in [
        "",
        "Cache-Control: no-store, max-age=60\r\n",
        "Cache-Control: private, max-age=60\r\n",
        "Cache-Control: max-age=60\r\nSet-Cookie: session=1\r\n",
        "Cache-Control: max-age=60\r\nVary: *\r\n",
    ] {
        let (upstream, _) = counting_upstream(headers);
        let gateway = caching_gateway(upstream);
        assert_eq!(gateway.get("/up", KEY).body, "answer 1");
        assert_eq!(gateway.get("/up", KEY).body, "answer 2", "{headers}");
    }
}

#[test]
fn a_route_without_the_setting_stores_nothing() {
    let (upstream, _) = counting_upstream("Cache-Control: max-age=60\r\n");
    let gateway = Gateway::start(Settings::default(), upstream);
    assert_eq!(gateway.get("/up", KEY).body, "answer 1");
    assert_eq!(gateway.get("/up", KEY).body, "answer 2");
}

#[test]
fn personal_requests_bypass_the_cache_and_clients_can_insist_on_a_new_answer() {
    let (upstream, _) = counting_upstream("Cache-Control: max-age=60\r\nVary: Accept\r\n");
    let gateway = caching_gateway(upstream);
    assert_eq!(gateway.get("/up", KEY).body, "answer 1");
    assert_eq!(get_with(&gateway, "/up", "Authorization: Bearer x").body, "answer 2");
    assert_eq!(gateway.get("/up", KEY).body, "answer 1");
    assert_eq!(get_with(&gateway, "/up", "Cache-Control: no-cache").body, "answer 3");
    assert_eq!(gateway.get("/up", KEY).body, "answer 3");
    assert_eq!(get_with(&gateway, "/up", "Accept: text/html").body, "answer 4");
}

#[test]
fn a_change_makes_the_stored_answer_disappear_for_everyone() {
    let (upstream, count) = counting_upstream("Cache-Control: max-age=60\r\n");
    let gateway = caching_gateway(upstream);
    gateway.get("/up/a", KEY);
    gateway.get("/up/a", OTHER_KEY);
    let delete = get_request("/up/a", KEY).replace("GET", "DELETE");
    assert_eq!(gateway.exchange(&delete).status, 200);
    assert_eq!(gateway.get("/up/a", OTHER_KEY).body, "answer 4");
    assert_eq!(count.load(Ordering::SeqCst), 4);
}

#[test]
fn an_answer_stops_being_used_when_its_time_is_over() {
    let (upstream, _) = counting_upstream("Cache-Control: max-age=1\r\n");
    let gateway = caching_gateway(upstream);
    assert_eq!(gateway.get("/up", KEY).body, "answer 1");
    wait_until("a new answer", || gateway.get("/up", KEY).body == "answer 2");
}

#[test]
fn a_truncated_answer_is_not_stored() {
    let upstream = upstream(|mut stream| {
        read_request(&mut stream);
        respond(
            &mut stream,
            "HTTP/1.1 200 OK\r\nCache-Control: max-age=60\r\nContent-Length: 100\r\n\r\npart",
        );
    });
    let gateway = caching_gateway(upstream);
    for _ in 0..2 {
        assert_eq!(gateway.get("/up", KEY).header("age"), None);
    }
}

#[test]
fn a_stored_answer_respects_permissions_and_limits() {
    let (upstream, _) = counting_upstream("Cache-Control: max-age=60\r\n");
    let config = Settings { burst: 2, ..Settings::default() }.to_toml(upstream);
    let gateway = Gateway::start_with(&with_route_settings(&config, "cache = true"));
    let statuses = [(); 3].map(|()| gateway.get("/up", KEY).status);
    assert_eq!(statuses, [200, 200, 429]);
}
