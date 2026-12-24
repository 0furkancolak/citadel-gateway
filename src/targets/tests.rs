use super::*;

fn targets(hosts: &[&str]) -> Targets {
    let parse = |host: &&str| Upstream::try_from(format!("http://{host}")).unwrap();
    Targets::new(hosts.iter().map(parse).collect())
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
