use super::*;

#[test]
fn requests_are_counted_by_route_key_and_kind_of_status() {
    let metrics = Metrics::default();
    for (status, elapsed) in [(200, 5), (204, 30), (404, 20_000)] {
        let status = StatusCode::from_u16(status).unwrap();
        metrics.record(Some("/a"), Some("mobile"), status, Duration::from_millis(elapsed));
    }
    metrics.record(None, None, StatusCode::UNAUTHORIZED, Duration::ZERO);
    let text = metrics.to_text(&[TargetState { route: "/a".into(), target: "up:80".into(), works: false }]);
    for line in [
        "# TYPE citadel_gateway_requests_total counter",
        r#"citadel_gateway_requests_total{route="/a",key="mobile",status="2xx"} 2"#,
        r#"citadel_gateway_requests_total{route="/a",key="mobile",status="4xx"} 1"#,
        r#"citadel_gateway_requests_total{route="-",key="-",status="4xx"} 1"#,
        r#"citadel_gateway_request_duration_seconds_bucket{route="/a",le="0.005"} 1"#,
        r#"citadel_gateway_request_duration_seconds_bucket{route="/a",le="0.05"} 2"#,
        r#"citadel_gateway_request_duration_seconds_bucket{route="/a",le="10"} 2"#,
        r#"citadel_gateway_request_duration_seconds_bucket{route="/a",le="+Inf"} 3"#,
        r#"citadel_gateway_request_duration_seconds_sum{route="/a"} 20.035"#,
        r#"citadel_gateway_request_duration_seconds_count{route="/a"} 3"#,
        r#"citadel_gateway_target_up{route="/a",target="up:80"} 0"#,
    ] {
        assert!(text.lines().any(|candidate| candidate == line), "{line}\n{text}");
    }
}

#[test]
fn label_values_are_escaped() {
    assert_eq!(label("a\"b\\c"), r#""a\"b\\c""#);
}
