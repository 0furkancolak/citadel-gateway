use super::*;

fn policy(origins: &[&str], allow_credentials: bool) -> Result<CorsPolicy, &'static str> {
    let allowed_origins = origins.iter().map(ToString::to_string).collect();
    CorsPolicy::try_from(CorsConfig { allowed_origins, allow_credentials })
}

#[test]
fn usable_origins_are_accepted() {
    policy(&["https://app.example", "http://localhost:3000", "http://[::1]:8000"], true).unwrap();
    policy(&["tauri://localhost", "chrome-extension://abcdef"], false).unwrap();
    policy(&["*"], false).unwrap();
}

#[test]
fn origins_that_can_never_match_or_match_too_much_are_refused() {
    for origins in [
        &[][..],
        &["null"],
        &["app.example"],
        &["https://app.example/"],
        &["https://app.example/path"],
        &["https://App.example"],
        &["https://*.example"],
        &["https://user@app.example"],
        &["https://"],
        &["://app.example"],
        &["*", "https://app.example"],
    ] {
        assert_eq!(policy(origins, false).err(), Some(ORIGIN_RULE), "{origins:?}");
    }
}

#[test]
fn a_wildcard_with_credentials_is_refused() {
    assert_eq!(policy(&["*"], true).err(), Some(CREDENTIALS_RULE));
}
