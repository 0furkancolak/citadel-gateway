use hyper::header::HeaderValue;

use super::*;

const FIRST_KEY: &str = "first-test-key-0123456789";
const SECOND_KEY: &str = "second-test-key-0123456789";

fn key_config(name: &str, key: &str) -> KeyConfig {
    KeyConfig {
        name: name.to_owned(),
        sha256: KeyHash::of(key.as_bytes()),
        rate_limit: None,
        allowed_prefixes: None,
        valid_until: None,
        quota: None,
    }
}

fn ring() -> KeyRing {
    let keys = vec![key_config("first", FIRST_KEY), key_config("second", SECOND_KEY)];
    KeyRing::new(keys, RateLimit::for_tests(1.0, 1))
}

fn identified_name(keys: &[&'static str]) -> Option<String> {
    let mut headers = HeaderMap::new();
    for key in keys {
        headers.append(API_KEY_HEADER, HeaderValue::from_static(key));
    }
    ring().identify(&headers).map(|client| client.name.clone())
}

#[test]
fn each_key_identifies_its_own_client() {
    assert_eq!(identified_name(&[FIRST_KEY]).as_deref(), Some("first"));
    assert_eq!(identified_name(&[SECOND_KEY]).as_deref(), Some("second"));
}

#[test]
fn missing_wrong_and_repeated_keys_identify_nobody() {
    assert_eq!(identified_name(&[]), None);
    assert_eq!(identified_name(&[""]), None);
    assert_eq!(identified_name(&["first-test-key-012345678"]), None);
    assert_eq!(identified_name(&[FIRST_KEY, FIRST_KEY]), None);
}

#[test]
fn hash_matches_the_published_sha256_vector_and_round_trips() {
    let hash = KeyHash::of(b"abc");
    let text = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(hash.to_string(), text);
    assert!(KeyHash::try_from(text.to_uppercase()) == Ok(hash));
}

#[test]
fn malformed_hashes_are_rejected() {
    for text in [String::new(), "ab".repeat(31), "zz".repeat(32), "é".repeat(32)] {
        assert!(KeyHash::try_from(text).is_err());
    }
}

#[test]
fn trailing_newline_is_not_part_of_a_new_key() {
    let expected = KeyHash::of(FIRST_KEY.as_bytes());
    for ending in ["", "\n", "\r\n"] {
        let input = format!("{FIRST_KEY}{ending}");
        assert!(hash_new_key(input.as_bytes()) == Ok(expected.clone()));
    }
}

#[test]
fn weak_or_unsendable_new_keys_are_rejected() {
    let too_long = "x".repeat(MAX_KEY_BYTES + 1);
    for input in ["", "short", "contains a space 0123456789", &too_long] {
        assert!(hash_new_key(input.as_bytes()).is_err());
    }
}

#[test]
fn a_restricted_client_stays_on_its_side_of_the_segment_boundary() {
    let prefix = PathPrefix::try_from("/api/v1".to_owned()).unwrap();
    let mut config = key_config("restricted", FIRST_KEY);
    config.allowed_prefixes = Some(vec![prefix]);
    let ring = KeyRing::new(vec![config], RateLimit::for_tests(1.0, 1));
    let client = &ring.0[0];
    for path in ["/api/v1", "/api/v1/", "/api/%761/x"] {
        assert!(client.may_access(path), "{path}");
    }
    for path in ["/", "/api", "/api/v10", "/api/v1/../v2", "/api//v1", "/api/v1%2F..%2Fv2", "/API/v1", "*"] {
        assert!(!client.may_access(path), "{path}");
    }
}
