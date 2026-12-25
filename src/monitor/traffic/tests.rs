use std::time::Duration;

use ratatui::Terminal;
use ratatui::backend::TestBackend;

use super::*;
use crate::metrics::{Metrics, TargetState};
use crate::monitor::{Status, view};
use hyper::StatusCode;

fn text_of(metrics: &Metrics) -> String {
    let target = TargetState { route: "/users".into(), target: "10.0.0.1:80".into(), works: false };
    metrics.to_text(&[target])
}

fn record(metrics: &Metrics, count: u32, status: StatusCode) {
    for _ in 0..count {
        metrics.record(Some("/users"), Some("odd \"name\\"), status, Duration::from_millis(20));
    }
}

/// Two readings, two seconds apart.
fn traffic() -> Traffic {
    let metrics = Metrics::default();
    let (mut traffic, start) = (Traffic::default(), Instant::now());
    record(&metrics, 10, StatusCode::OK);
    traffic.update(Snapshot::read(&text_of(&metrics)), start);
    record(&metrics, 4, StatusCode::OK);
    record(&metrics, 2, StatusCode::BAD_GATEWAY);
    traffic.update(Snapshot::read(&text_of(&metrics)), start + Duration::from_secs(2));
    traffic
}

#[test]
fn rates_come_from_the_difference_of_two_readings() {
    let traffic = traffic();
    let [route] = traffic.routes.as_slice() else { panic!("one route expected") };
    assert_eq!((route.requests_per_second, route.total_requests), (3.0, 16.0));
    assert_eq!((route.client_errors_per_second, route.server_errors_per_second), (0.0, 1.0));
    assert!((route.mean_milliseconds.unwrap() - 20.0).abs() < 0.001);
    assert_eq!(traffic.keys[0].name, "odd \"name\\");
    assert!(!traffic.targets()[0].works);
}

#[test]
fn a_restarted_gateway_does_not_cause_negative_rates() {
    let mut traffic = traffic();
    let restarted = Metrics::default();
    record(&restarted, 1, StatusCode::OK);
    traffic.update(Snapshot::read(&text_of(&restarted)), Instant::now() + Duration::from_secs(3));
    assert!(traffic.routes[0].requests_per_second > 0.0);
    assert_eq!(traffic.routes[0].total_requests, 1.0);
}

#[test]
fn damaged_lines_are_skipped() {
    for text in ["", "x", "x{", "x{a=\"b", "x{a=\"b\"}", "x{a=\"b\"} y", "x{a=\"\\", "x} 1"] {
        assert!(Snapshot::read(text).routes.is_empty(), "{text}");
    }
}

fn screen(status: &Status, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let address = "127.0.0.1:9464".parse().unwrap();
    terminal.draw(|frame| view::draw(frame, address, status, &traffic())).unwrap();
    terminal.backend().to_string()
}

#[test]
fn the_screen_shows_routes_keys_and_targets() {
    let screen = screen(&Status::Connected, 90, 20);
    for expected in ["3.0 req/s", "/users", "odd \"name\\", "16", "20.0", "10.0.0.1:80", "left out"] {
        assert!(screen.contains(expected), "{expected}\n{screen}");
    }
}

#[test]
fn a_lost_connection_is_visible_and_tiny_screens_do_not_crash() {
    assert!(screen(&Status::Unreachable("no connection".to_owned()), 90, 20).contains("no connection"));
    for (width, height) in [(1, 1), (10, 3), (200, 5)] {
        screen(&Status::Connected, width, height);
    }
}

#[test]
fn only_the_routes_table_has_a_duration_column() {
    let screen = screen(&Status::Connected, 90, 20);
    let (routes, keys) = screen.split_once("Keys").unwrap();
    assert!(routes.contains("avg ms"), "{screen}");
    assert!(
        keys.contains("req/s") && !keys.contains("avg ms"),
        "durations are not measured per key\n{screen}"
    );
}
