use super::*;

const OPEN_TIME: Duration = Duration::from_millis(100);

fn breaker() -> CircuitBreaker {
    CircuitBreaker { failures: NonZeroU32::new(2).unwrap(), open_ms: NonZeroU64::new(100).unwrap() }
}

#[test]
fn only_failures_in_a_row_open_the_circuit() {
    let (breaker, mut circuit, now) = (breaker(), Circuit::default(), Instant::now());
    for outcome in [Outcome::Failure, Outcome::Success, Outcome::Failure] {
        breaker.record(&mut circuit, outcome, now);
        assert_eq!(breaker.admit(&mut circuit, now), Ok(()));
    }
    breaker.record(&mut circuit, Outcome::Failure, now);
    assert_eq!(breaker.admit(&mut circuit, now), Err(OPEN_TIME));
}

#[test]
fn one_trial_decides_whether_the_circuit_closes() {
    let (breaker, mut circuit, start) = (breaker(), Circuit::default(), Instant::now());
    breaker.record(&mut circuit, Outcome::Failure, start);
    breaker.record(&mut circuit, Outcome::Failure, start);

    let later = start + OPEN_TIME;
    assert_eq!(breaker.admit(&mut circuit, later), Ok(()), "the trial");
    assert_eq!(breaker.admit(&mut circuit, later), Err(OPEN_TIME), "everyone else waits for it");
    breaker.record(&mut circuit, Outcome::Failure, later);
    assert!(breaker.admit(&mut circuit, later).is_err());

    let much_later = later + OPEN_TIME;
    assert_eq!(breaker.admit(&mut circuit, much_later), Ok(()));
    breaker.record(&mut circuit, Outcome::Success, much_later);
    assert_eq!(breaker.admit(&mut circuit, much_later), Ok(()));
    assert_eq!(breaker.admit(&mut circuit, much_later), Ok(()));
}
