use super::*;

#[test]
fn keys_are_long_and_never_repeat() {
    let (first, second) = (random_key().unwrap(), random_key().unwrap());
    assert_ne!(first, second);
    assert_eq!(first.len(), PREFIX.len() + RANDOM_BYTES * 2);
}

#[test]
fn the_entry_is_valid_toml_without_the_key() {
    let entry = config_entry("odd \"name\\", "cgw_example");
    assert!(!entry.contains("cgw_example"));
    let parsed: toml::Table = entry.parse().unwrap();
    assert_eq!(parsed["keys"][0]["name"].as_str(), Some("odd \"name\\"));
}
