use super::*;

fn id_for(given: &[&'static str]) -> String {
    let mut headers = HeaderMap::new();
    for value in given {
        headers.append(REQUEST_ID_HEADER, HeaderValue::from_static(value));
    }
    for_request(&headers)
}

#[test]
fn a_plain_id_is_kept() {
    assert_eq!(id_for(&["Trace_1.a-b"]), "Trace_1.a-b");
}

#[test]
fn anything_else_gets_a_new_unique_id() {
    let too_long = "x".repeat(MAX_LENGTH + 1).leak();
    let mut ids: Vec<String> =
        [&[][..], &[""], &["a b"], &["\"}"], &["a", "b"], &[too_long]].map(id_for).into();
    assert!(ids.iter().all(|id| id.contains('-') && id.len() > 16), "{ids:?}");
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 6);
}
