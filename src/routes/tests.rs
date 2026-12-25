use super::*;

enum Prefix {
    Keep,
    Strip,
}

fn route(prefix: &str, upstream: &str, handling: Prefix) -> Route {
    route_with(prefix, upstream, &format!("strip_prefix = {}", matches!(handling, Prefix::Strip)))
}

fn route_with(prefix: &str, upstream: &str, settings: &str) -> Route {
    toml::from_str(&format!("prefix = {prefix:?}\nupstream = \"http://{upstream}\"\n{settings}")).unwrap()
}

fn only_target(route: &Route) -> &Target {
    route.targets().unwrap().in_order_of_preference(Instant::now())[0]
}

fn upstream_for(routes: &[Route], path: &str) -> Option<String> {
    find(routes, None, path).map(|route| only_target(route).authority().to_string())
}

#[test]
fn longest_prefix_wins_on_segment_boundaries() {
    let routes =
        [route("/users", "users:80", Prefix::Keep), route("/users/admin/", "admin:80", Prefix::Keep)];
    assert_eq!(upstream_for(&routes, "/users").as_deref(), Some("users:80"));
    assert_eq!(upstream_for(&routes, "/users/7").as_deref(), Some("users:80"));
    assert_eq!(upstream_for(&routes, "/users/admin/x").as_deref(), Some("admin:80"));
    assert_eq!(upstream_for(&routes, "/users-old"), None);
    assert_eq!(upstream_for(&routes, "/"), None);
}

#[test]
fn root_prefix_catches_every_path_but_not_the_asterisk_form() {
    let routes = [route("/", "all:80", Prefix::Keep)];
    assert!(find(&routes, None, "/").is_some());
    assert!(find(&routes, None, "/anything").is_some());
    assert!(find(&routes, None, "*").is_none());
}

#[test]
fn upstream_uri_keeps_or_strips_the_prefix() {
    let requested: Uri = "/api/users?page=2".parse().unwrap();
    let kept = route("/api", "up:81", Prefix::Keep);
    let stripped = route("/api", "up:81", Prefix::Strip);
    assert_eq!(kept.upstream_uri(&requested, only_target(&kept)).unwrap(), "http://up:81/api/users?page=2");
    assert_eq!(
        stripped.upstream_uri(&requested, only_target(&stripped)).unwrap(),
        "http://up:81/users?page=2"
    );
    assert_eq!(
        stripped.upstream_uri(&"/api".parse().unwrap(), only_target(&stripped)).unwrap(),
        "http://up:81/"
    );
}

#[test]
fn stripping_cannot_change_the_upstream_host() {
    let stripped = route("/api", "up:81", Prefix::Strip);
    let uri =
        stripped.upstream_uri(&"/api//evil.example/x".parse().unwrap(), only_target(&stripped)).unwrap();
    assert_eq!(uri.authority().unwrap(), "up:81");
    assert_eq!(uri.path(), "//evil.example/x");
}

#[test]
fn dot_segments_are_found_in_every_encoding() {
    for path in [
        "/a/../b",
        "/a/..",
        "/./a",
        "/a/%2e%2E/b",
        "/a/.%2e/b",
        "/a%2f..%2Fb",
        "/a/..\\b",
        "/a%5c..",
        "/a/..;/b",
        "/a/..;x=1",
        "/a/..%3bx/b",
        "/a/%252e%252e/b",
        "/a/%25252E./b",
        "/a/%%32%65./b",
        "/a%252f..",
    ] {
        assert!(has_dot_segment(path), "{path}");
    }
    for path in ["/", "/a/..b", "/a.b/...", "/.well-known/x", "/a;..", "/100%25", "/%zz", "/a%"] {
        assert!(!has_dot_segment(path), "{path}");
    }
}

#[test]
fn deeply_nested_escapes_are_decoded_in_linear_time() {
    let nested = format!("/%{}2e%2e", "25".repeat(100_000));
    assert!(has_dot_segment(&nested));
}

#[test]
fn differently_encoded_spellings_of_a_prefix_match() {
    let routes = [
        route("/ürün", "raw:80", Prefix::Keep),
        route("/%C5%9Fube", "encoded:80", Prefix::Keep),
        route("/users", "plain:80", Prefix::Keep),
    ];
    for (path, upstream) in [
        ("/%C3%BCr%C3%BCn/1", "raw:80"),
        ("/%c3%bcr%c3%bcn", "raw:80"),
        ("/%c5%9fube/1", "encoded:80"),
        ("/%C5%9Fub%65", "encoded:80"),
        ("/%75sers/1", "plain:80"),
    ] {
        assert_eq!(upstream_for(&routes, path).as_deref(), Some(upstream), "{path}");
    }
}

#[test]
fn normalized_matching_keeps_the_segment_boundary() {
    let routes = [route("/users", "users:80", Prefix::Keep)];
    for path in ["/users%2F1", "/users%2f..", "%2Fusers", "/users%00", "/%2575sers", "/users%", "/USERS"] {
        assert_eq!(upstream_for(&routes, path), None, "{path}");
    }
}

#[test]
fn stripping_a_differently_encoded_prefix_leaves_the_rest_untouched() {
    let stripped = route("/ürün", "up:81", Prefix::Strip);
    let uri = stripped
        .upstream_uri(&"/%c3%bcr%c3%bcn/%c5%9f%2Fx/?q=%c3".parse().unwrap(), only_target(&stripped))
        .unwrap();
    assert_eq!(uri, "http://up:81/%c5%9f%2Fx/?q=%c3");
}

#[test]
fn a_route_for_the_host_wins_over_a_longer_prefix_for_every_host() {
    let routes = [
        route_with("/", "a:80", "host = \"a.example\""),
        route_with("/api", "any:80", ""),
        route_with("/api", "b:80", "host = \"b.example\""),
    ];
    let upstream_of = |host: &str, path: &str| {
        let host = HostName::try_from(host.to_owned()).unwrap();
        find(&routes, Some(&host), path).map(|route| only_target(route).authority().to_string())
    };
    assert_eq!(upstream_of("a.example", "/api/x").as_deref(), Some("a:80"));
    assert_eq!(upstream_of("b.example", "/api/x").as_deref(), Some("b:80"));
    assert_eq!(upstream_of("c.example", "/api/x").as_deref(), Some("any:80"));
    assert_eq!(upstream_of("b.example", "/other"), None);
    assert_eq!(upstream_for(&routes, "/api").as_deref(), Some("any:80"));
}
