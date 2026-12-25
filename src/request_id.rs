//! Names each request, so that one request can be found in the logs of every server it passed.

use std::hash::{BuildHasher, RandomState};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use hyper::header::{HeaderMap, HeaderName, HeaderValue};

#[cfg(test)]
mod tests;

pub const REQUEST_ID_HEADER: HeaderName = HeaderName::from_static("x-request-id");

const MAX_LENGTH: usize = 64;

/// Differs between runs of the program, so that restarting the count repeats no id. Unique but
/// not secret.
static RUN: LazyLock<u64> = LazyLock::new(|| RandomState::new().hash_one(std::process::id()));
static NEXT: AtomicU64 = AtomicU64::new(1);

/// The id that came with the request if it is harmless in a log, or else a new one.
pub fn for_request(headers: &HeaderMap) -> String {
    let mut given = headers.get_all(REQUEST_ID_HEADER).iter();
    let usable = given.next().and_then(usable_text);
    match usable {
        Some(id) if given.next().is_none() => id.to_owned(),
        _ => format!("{:016x}-{:x}", *RUN, NEXT.fetch_add(1, Ordering::Relaxed)),
    }
}

fn usable_text(value: &HeaderValue) -> Option<&str> {
    let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
    let text = value.to_str().ok()?;
    let is_usable = !text.is_empty() && text.len() <= MAX_LENGTH && text.bytes().all(is_plain);
    is_usable.then_some(text)
}

pub fn attach(id: &str, headers: &mut HeaderMap) {
    if let Ok(value) = HeaderValue::from_str(id) {
        headers.insert(REQUEST_ID_HEADER, value);
    }
}
