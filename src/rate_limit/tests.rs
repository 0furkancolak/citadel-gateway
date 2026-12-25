use super::*;

fn bucket(requests_per_second: f64, burst: u32) -> (TokenBucket, Instant) {
    let bucket = TokenBucket::new(RateLimit::for_tests(requests_per_second, burst));
    let start = bucket.level.lock().unwrap().updated;
    (bucket, start)
}

#[test]
fn burst_is_allowed_then_the_wait_is_reported() {
    let (bucket, start) = bucket(2.0, 3);
    for _ in 0..3 {
        assert_eq!(bucket.take(start), Ok(()));
    }
    assert_eq!(bucket.take(start), Err(Duration::from_millis(500)));
}

#[test]
fn tokens_return_at_the_configured_rate() {
    let (bucket, start) = bucket(2.0, 1);
    assert_eq!(bucket.take(start), Ok(()));
    assert!(bucket.take(start + Duration::from_millis(250)).is_err());
    assert_eq!(bucket.take(start + Duration::from_millis(500)), Ok(()));
}

#[test]
fn idle_time_never_exceeds_the_burst() {
    let (bucket, start) = bucket(100.0, 2);
    let later = start + Duration::from_secs(3600);
    assert_eq!(bucket.take(later), Ok(()));
    assert_eq!(bucket.take(later), Ok(()));
    assert!(bucket.take(later).is_err());
}

#[test]
fn an_earlier_timestamp_does_not_refill_twice() {
    let (bucket, start) = bucket(1.0, 1);
    let later = start + Duration::from_secs(10);
    assert_eq!(bucket.take(later), Ok(()));
    assert!(bucket.take(start).is_err());
    assert!(bucket.take(later).is_err());
}

#[test]
fn a_changed_limit_keeps_the_level_but_not_more_than_the_new_burst() {
    let (bucket, start) = bucket(1.0, 5);
    assert_eq!(bucket.take(start), Ok(()));
    bucket.change_limit(RateLimit::for_tests(1.0, 2), start);
    assert_eq!(bucket.take(start), Ok(()));
    assert_eq!(bucket.take(start), Ok(()));
    assert!(bucket.take(start).is_err());
    bucket.change_limit(RateLimit::for_tests(4.0, 100), start);
    assert_eq!(bucket.take(start), Err(Duration::from_millis(250)));
}
