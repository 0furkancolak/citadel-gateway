use hyper::{Method, Request, StatusCode};

use super::*;
use policy::{Freshness, freshness, varying_headers};

fn headers(entries: &[(&'static str, &'static str)]) -> HeaderMap {
    entries.iter().map(|(name, value)| (name.parse().unwrap(), HeaderValue::from_static(value))).collect()
}

fn lifetime(entries: &[(&'static str, &'static str)]) -> Option<u64> {
    let mut map = HeaderMap::new();
    for (name, value) in entries {
        map.append(*name, HeaderValue::from_static(value));
    }
    freshness(StatusCode::OK, &map).map(|freshness| freshness.remaining.as_secs())
}

#[test]
fn only_a_stated_and_unrestricted_lifetime_counts() {
    assert_eq!(lifetime(&[("cache-control", "public, Max-Age=60")]), Some(60));
    assert_eq!(lifetime(&[("cache-control", "max-age=60, s-maxage=10")]), Some(10));
    assert_eq!(lifetime(&[("cache-control", "max-age=60"), ("age", "20")]), Some(40));
    assert_eq!(lifetime(&[("cache-control", "max-age=60"), ("cache-control", "max-age=5")]), Some(5));
    assert_eq!(lifetime(&[("cache-control", "max-age=99999999999999999999999")]), Some(365 * 24 * 60 * 60));
    for refused in [
        &[][..],
        &[("expires", "Fri, 01 Jan 2100 00:00:00 GMT")],
        &[("cache-control", "max-age=0")],
        &[("cache-control", "max-age=-1")],
        &[("cache-control", "max-age=\"60\"")],
        &[("cache-control", "max-age=60, max-age=x")],
        &[("cache-control", "max-age=60, s-maxage=0")],
        &[("cache-control", "max-age=60, private")],
        &[("cache-control", "max-age=60, private=\"set-cookie\"")],
        &[("cache-control", "max-age=60"), ("cache-control", "no-store")],
        &[("cache-control", "max-age=60, NO-CACHE")],
        &[("cache-control", "max-age=60"), ("set-cookie", "a=b")],
        &[("cache-control", "max-age=60"), ("age", "60")],
        &[("cache-control", "max-age=60"), ("age", "x")],
    ] {
        assert_eq!(lifetime(refused), None, "{refused:?}");
    }
    let lively = headers(&[("cache-control", "max-age=60")]);
    assert_eq!(freshness(StatusCode::NOT_FOUND, &lively), None);
    let expected = Freshness { age: Duration::ZERO, remaining: Duration::from_secs(60) };
    assert_eq!(freshness(StatusCode::OK, &lively), Some(expected));
}

fn use_of(method: Method, entries: &[(&'static str, &'static str)]) -> CacheUse {
    let mut request = Request::new(());
    *request.method_mut() = method;
    *request.headers_mut() = headers(entries);
    CacheUse::of(&request.into_parts().0)
}

#[test]
fn personal_partial_and_changing_requests_bypass_the_cache() {
    assert_eq!(use_of(Method::GET, &[("accept", "*/*")]), CacheUse::ReadAndStore);
    for method in [Method::HEAD, Method::POST, Method::OPTIONS] {
        assert_eq!(use_of(method, &[]), CacheUse::None);
    }
    for name in ["authorization", "cookie", "range", "if-none-match", "upgrade"] {
        assert_eq!(use_of(Method::GET, &[(name, "x")]), CacheUse::None, "{name}");
    }
    assert_eq!(use_of(Method::GET, &[("cache-control", "no-store")]), CacheUse::None);
    for entry in [("cache-control", "no-cache"), ("cache-control", "max-age=0"), ("pragma", "no-cache")] {
        assert_eq!(use_of(Method::GET, &[entry]), CacheUse::StoreOnly, "{entry:?}");
    }
}

#[test]
fn a_response_that_varies_with_unknown_things_is_not_kept() {
    let request = headers(&[("accept", "text/html")]);
    let varying = varying_headers(&headers(&[("vary", "Accept, X-Other")]), &request).unwrap();
    assert_eq!(varying[0], ("accept".parse().unwrap(), vec![HeaderValue::from_static("text/html")]));
    assert_eq!(varying[1], ("x-other".parse().unwrap(), vec![]));
    for vary in ["*", "Accept, *", "X-Forwarded-For", "X-Request-Id", "not a name"] {
        assert_eq!(varying_headers(&headers(&[("vary", vary)]), &request), None, "{vary}");
    }
}

fn entry(bytes: usize, lifetime: Duration) -> Entry {
    let now = Instant::now();
    Entry {
        headers: HeaderMap::new(),
        body: Bytes::new(),
        varies_with: Vec::new(),
        age_when_stored: Duration::ZERO,
        stored_at: now,
        fresh_until: now + lifetime,
        bytes,
    }
}

fn key(path: &str) -> CacheKey {
    CacheKey { client: "a".into(), route: "/".into(), path_and_query: path.into() }
}

#[test]
fn the_cache_never_grows_beyond_its_limit() {
    let cache = ResponseCache::new(1000);
    for number in 0..200 {
        let lifetime = Duration::from_secs(1000 + number);
        cache.store(key(&format!("/{number}")), entry(100, lifetime), 0);
        let entries = cache.entries();
        assert!(entries.bytes <= 1000);
        assert_eq!(entries.bytes, entries.by_key.len() * 100);
    }
    assert!(cache.entries().by_key.contains_key(&key("/199")), "the freshest entry stays");
    cache.store(key("/huge"), entry(1001, Duration::from_secs(5000)), 0);
    assert!(!cache.entries().by_key.contains_key(&key("/huge")));
}

#[test]
fn an_answer_requested_before_an_invalidation_is_not_stored() {
    let cache = ResponseCache::new(1000);
    let lifetime = Duration::from_secs(60);
    for path in ["/a", "/%61?q=1", "/ab"] {
        cache.store(key(path), entry(1, lifetime), 0);
    }
    cache.invalidate("/", "/a");
    assert_eq!(cache.entries().by_key.len(), 1);
    cache.store(key("/a"), entry(1, lifetime), 0);
    assert_eq!(cache.entries().by_key.len(), 1);
    cache.store(key("/a"), entry(1, lifetime), 1);
    assert_eq!(cache.entries().by_key.len(), 2);
}
