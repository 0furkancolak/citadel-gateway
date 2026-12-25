use super::*;

fn reply(status: u16, body: &str) -> Result<FixedReply, &'static str> {
    FixedReply::try_from(FixedReplyConfig { status, body: body.to_owned(), content_type: plain_text() })
}

#[test]
fn only_final_statuses_with_a_fitting_body_are_accepted() {
    for (status, body) in [(200, "x"), (404, ""), (204, ""), (599, "x")] {
        assert!(reply(status, body).is_ok(), "{status}");
    }
    for (status, body) in [(0, ""), (101, ""), (199, ""), (600, ""), (204, "x"), (304, "x")] {
        assert!(reply(status, body).is_err(), "{status}");
    }
}
