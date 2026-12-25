use super::*;

fn targets(hosts: &[&str]) -> Targets {
    let parse = |host: &&str| Upstream::try_from(format!("http://{host}")).unwrap();
    Targets::new(hosts.iter().map(parse).collect(), FailurePolicy::default())
}

fn order(targets: &Targets, now: Instant) -> String {
    let hosts = targets.in_order_of_preference(now);
    hosts.iter().map(|target| target.authority().as_str()).collect()
}

#[test]
fn the_turn_moves_on_with_every_request() {
    let targets = targets(&["a", "b", "c"]);
    let now = Instant::now();
    let orders: Vec<String> = (0..4).map(|_| order(&targets, now)).collect();
    assert_eq!(orders, ["abc", "bca", "cab", "abc"]);
}

#[test]
fn an_excluded_target_comes_last_until_its_time_is_over() {
    let targets = targets(&["a", "b", "c"]);
    let now = Instant::now();
    targets.targets[0].exclude(now);
    assert_eq!(order(&targets, now), "bca");
    assert_eq!(order(&targets, now), "bca");
    assert_eq!(order(&targets, now), "cba");
    assert_eq!(order(&targets, now + EXCLUSION), "abc");
}

#[test]
fn targets_are_still_offered_when_all_are_excluded() {
    let targets = targets(&["a", "b"]);
    let now = Instant::now();
    targets.targets.iter().for_each(|target| target.exclude(now));
    assert_eq!(order(&targets, now), "ab");
}

#[test]
fn weights_decide_the_share_and_the_turns_are_mixed() {
    assert_eq!(mixed_schedule(&[1, 1, 1]), [0, 1, 2]);
    assert_eq!(mixed_schedule(&[3, 1]), [0, 0, 1, 0]);
    let schedule = mixed_schedule(&[5, 1, 1]);
    assert_eq!(schedule, [0, 0, 1, 0, 2, 0, 0]);
}

#[test]
fn an_unhealthy_target_comes_last_only_while_health_is_checked() {
    let checked = FailurePolicy {
        health_check: HealthCheck::new(Some("/".to_owned()), None, None).unwrap(),
        circuit_breaker: None,
    };
    let mut targets = targets(&["a", "b"]);
    targets.targets[0].set_health(Health::Bad);
    let now = Instant::now();
    assert_eq!(order(&targets, now), "ab");
    targets.policy = checked;
    assert_eq!([order(&targets, now), order(&targets, now)], ["ba", "ba"]);
    targets.targets[0].set_health(Health::Good);
    assert_eq!([order(&targets, now), order(&targets, now)], ["ba", "ab"]);
}

#[test]
fn a_new_config_keeps_what_is_known_about_its_targets() {
    let (old, mut new) = (targets(&["a", "b"]), targets(&["c", "a"]));
    let now = Instant::now();
    old.targets[0].exclude(now);
    new.keep_state_of(&old);
    assert_eq!([order(&new, now), order(&new, now)], ["ca", "ca"]);
}
