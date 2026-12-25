use super::*;

fn networks(texts: &[&str]) -> Vec<Network> {
    texts.iter().map(|text| Network::try_from(text.to_string()).unwrap()).collect()
}

fn address(text: &str) -> IpAddr {
    text.parse().unwrap()
}

#[test]
fn networks_contain_exactly_their_addresses() {
    for (network, inside, outside) in [
        ("10.0.0.0/8", "10.255.0.1", "11.0.0.1"),
        ("10.0.0.0/8", "::ffff:10.0.0.1", "::10.0.0.1"),
        ("192.0.2.7", "192.0.2.7", "192.0.2.6"),
        ("192.0.2.128/25", "192.0.2.200", "192.0.2.127"),
        ("0.0.0.0/0", "8.8.8.8", "::1"),
        ("2001:db8::/32", "2001:db8:1::1", "2001:db9::1"),
        ("::1", "::1", "::2"),
    ] {
        let network = Network::try_from(network.to_owned()).unwrap();
        assert!(network.contains(address(inside)), "{network:?} {inside}");
        assert!(!network.contains(address(outside)), "{network:?} {outside}");
    }
}

#[test]
fn malformed_networks_are_refused() {
    for text in ["", "10.0.0.0/33", "::/129", "10.0.0.0/", "10.0.0/8", "example.org", "10.0.0.0/-1"] {
        assert!(Network::try_from(text.to_owned()).is_err(), "{text}");
    }
}

#[test]
fn denied_addresses_lose_even_if_they_are_allowed() {
    let rules = AddressRules { allowed: Some(networks(&["10.0.0.0/8"])), denied: networks(&["10.0.0.5"]) };
    assert!(rules.admit(address("10.0.0.4")));
    assert!(!rules.admit(address("10.0.0.5")));
    assert!(!rules.admit(address("192.0.2.1")));
    assert!(AddressRules::default().admit(address("192.0.2.1")));
}

#[test]
fn only_trusted_hops_can_name_the_client() {
    let trusted = networks(&["10.0.0.0/8"]);
    let client = |peer: &str, forwarded: &[&'static str]| {
        let mut headers = HeaderMap::new();
        for value in forwarded {
            headers.append(FORWARDED_FOR, value.parse().unwrap());
        }
        client_behind(address(peer), &headers, &trusted).to_string()
    };
    // An untrusted peer can claim what it wants.
    assert_eq!(client("192.0.2.1", &["198.51.100.1"]), "192.0.2.1");
    assert_eq!(client("10.0.0.1", &["198.51.100.1"]), "198.51.100.1");
    // The client wrote the first entry, the proxies added the others.
    assert_eq!(client("10.0.0.1", &["1.2.3.4, 198.51.100.1", "10.0.0.2"]), "198.51.100.1");
    assert_eq!(client("10.0.0.1", &["[2001:db8::1]:443"]), "2001:db8::1");
    assert_eq!(client("10.0.0.1", &["198.51.100.1, nonsense"]), "10.0.0.1");
    assert_eq!(client("10.0.0.1", &[]), "10.0.0.1");
}
