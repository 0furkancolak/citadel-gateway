use super::*;

fn address(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn is_blocked(failed: &FailedKeys, text: &str) -> bool {
    failed.check(address(text), Instant::now()).is_err()
}

#[test]
fn only_the_guessing_address_is_blocked_and_it_recovers() {
    let failed = FailedKeys::new(RateLimit::for_tests(1.0, 2));
    let now = Instant::now();
    failed.record(address("192.0.2.1"), now);
    assert_eq!(failed.check(address("192.0.2.1"), now), Ok(()));
    failed.record(address("192.0.2.1"), now);
    assert!(failed.check(address("192.0.2.1"), now).is_err());
    assert_eq!(failed.check(address("192.0.2.2"), now), Ok(()));
    assert_eq!(failed.check(address("192.0.2.1"), now + Duration::from_secs(2)), Ok(()));
}

#[test]
fn an_ipv6_network_counts_as_one_client() {
    let failed = FailedKeys::new(RateLimit::for_tests(0.001, 1));
    failed.record(address("2001:db8:0:1::1"), Instant::now());
    assert!(is_blocked(&failed, "2001:db8:0:1:ffff::9"));
    assert!(!is_blocked(&failed, "2001:db8:0:2::1"));
}

#[test]
fn an_ipv4_client_is_the_same_on_a_dual_stack_socket() {
    let failed = FailedKeys::new(RateLimit::for_tests(0.001, 1));
    failed.record(address("::ffff:192.0.2.1"), Instant::now());
    assert!(is_blocked(&failed, "192.0.2.1"));
    assert!(!is_blocked(&failed, "::ffff:192.0.2.2"));
}

#[test]
fn the_number_of_tracked_addresses_is_bounded() {
    let failed = FailedKeys::new(RateLimit::for_tests(0.001, 2));
    let now = Instant::now();
    let persistent = address("192.0.2.1");
    failed.record(persistent, now);
    failed.record(persistent, now);
    for number in 0..MAX_TRACKED_ADDRESSES as u32 + 50 {
        failed.record(std::net::Ipv4Addr::from_bits(number).into(), now);
    }
    assert_eq!(failed.attempts().buckets.len(), MAX_TRACKED_ADDRESSES);
    assert!(failed.check(persistent, now).is_err(), "the worst offender must be kept");
}
