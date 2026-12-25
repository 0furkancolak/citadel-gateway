use super::*;

fn rules(remove: &[&str], set: &[(&str, &str)]) -> Result<HeaderRules, &'static str> {
    HeaderRules::try_from(HeaderRulesConfig {
        remove: remove.iter().map(ToString::to_string).collect(),
        set: set.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect(),
    })
}

#[test]
fn headers_are_removed_and_replaced() {
    let mut headers = HeaderMap::new();
    for (name, value) in [("server", "x"), ("x-a", "1"), ("x-a", "2"), ("x-b", "kept")] {
        headers.append(name, value.parse().unwrap());
    }
    rules(&["Server"], &[("X-A", "new")]).unwrap().apply(&mut headers);
    assert!(!headers.contains_key("server"));
    assert_eq!(headers.get_all("x-a").iter().collect::<Vec<_>>(), ["new"]);
    assert_eq!(headers["x-b"], "kept");
}

#[test]
fn managed_and_malformed_headers_are_refused() {
    for name in [
        "Connection",
        "Transfer-Encoding",
        "Content-Length",
        "Host",
        "X-API-Key",
        "X-Forwarded-For",
        "a b",
        "",
    ] {
        assert!(rules(&[name], &[]).is_err(), "{name}");
        assert!(rules(&[], &[(name, "x")]).is_err(), "{name}");
    }
    assert!(rules(&[], &[("X-A", "line\r\nbreak: 1")]).is_err());
}

#[test]
fn values_do_not_show_up_in_debug_output() {
    let rules = rules(&[], &[("Authorization", "hidden-value")]).unwrap();
    assert!(!format!("{rules:?}").contains("hidden-value"));
}
