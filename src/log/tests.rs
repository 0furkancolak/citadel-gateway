use std::time::UNIX_EPOCH;

use super::*;

fn entry() -> Access<'static> {
    Access {
        request_id: "id-1",
        address: [127, 0, 0, 1].into(),
        client: None,
        method: &Method::GET,
        route: None,
        path: "/a",
        status: StatusCode::OK,
        elapsed: Duration::from_millis(7),
    }
}

#[test]
fn json_lines_have_a_fixed_set_of_fields() {
    let anonymous = r#"{"time":"1970-01-01T00:00:00.000Z","request_id":"id-1","address":"127.0.0.1","client":null,"method":"GET","route":null,"path":"/a","status":200,"duration_ms":7}"#;
    assert_eq!(as_json(&entry(), UNIX_EPOCH), anonymous);
}

#[test]
fn json_text_cannot_be_broken_out_of() {
    assert_eq!(json_text("a\"b\\c\nd\u{7f}ü"), r#""a\"b\\c\u000ad\u007fü""#);
}
