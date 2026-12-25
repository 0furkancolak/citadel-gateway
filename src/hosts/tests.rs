use super::*;

fn requested(uri: &str, hosts: &[&'static str]) -> Option<String> {
    let mut headers = HeaderMap::new();
    for host in hosts {
        headers.append(HOST, host.parse().unwrap());
    }
    HostName::requested_by(&uri.parse().unwrap(), &headers).map(|host| host.to_string())
}

#[test]
fn spelling_and_port_do_not_matter() {
    for host in ["api.example", "API.Example:8080", "api.example."] {
        assert_eq!(requested("/", &[host]).as_deref(), Some("api.example"), "{host}");
    }
    assert_eq!(requested("/", &["[::1]:80"]).as_deref(), Some("[::1]"));
}

#[test]
fn a_full_url_wins_over_the_header() {
    assert_eq!(requested("http://a.example/x", &["b.example"]).as_deref(), Some("a.example"));
}

#[test]
fn an_unclear_host_is_none() {
    for hosts in [&[][..], &[""], &["a.example", "b.example"], &["a b"]] {
        assert_eq!(requested("/", hosts), None, "{hosts:?}");
    }
}

#[test]
fn only_plain_names_are_accepted_in_the_config() {
    assert!(HostName::try_from("API.example".to_owned()).is_ok());
    for text in ["", "a.example:80", "http://a.example", "*.example", "user@a.example", "a b"] {
        assert!(HostName::try_from(text.to_owned()).is_err(), "{text}");
    }
}
