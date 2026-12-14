#![cfg(test)]

use std::net::IpAddr;

use config::network::{TRUSTED_PROXIES_VAR, forwarded_ip};
use config::{ConfigError, IpRange, Settings, TrustedProxies, client_ip};

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn trusted(value: &str) -> TrustedProxies {
    TrustedProxies::parse(value).unwrap()
}

fn settings(value: Option<&str>) -> Result<Settings, ConfigError> {
    let value = value.map(str::to_string);
    Settings::from_lookup(&move |name: &str| {
        (name == TRUSTED_PROXIES_VAR).then(|| value.clone())?
    })
}

#[test]
fn empty_or_unset_trusts_nobody() {
    assert_eq!(TRUSTED_PROXIES_VAR, "APP_TRUSTED_PROXIES");
    for value in [None, Some(""), Some("  "), Some(" , ,")] {
        let proxies = settings(value).unwrap().trusted_proxies;
        assert_eq!(proxies, TrustedProxies::default(), "{value:?}");
        assert!(proxies.ranges().is_empty());
        assert!(!proxies.contains(ip("198.51.100.1")));
    }
}

#[test]
fn addresses_and_ranges_of_both_families_are_parsed() {
    let proxies = settings(Some(
        " 198.51.100.1, 203.0.113.0/24 ,2001:db8::/48,2001:db8:1::5",
    ));
    let proxies = proxies.unwrap().trusted_proxies;
    let expected = [
        "198.51.100.1/32",
        "203.0.113.0/24",
        "2001:db8::/48",
        "2001:db8:1::5/128",
    ];
    let expected: Vec<IpRange> = expected
        .iter()
        .map(|e| IpRange::parse(e).unwrap())
        .collect();
    assert_eq!(proxies.ranges(), expected.as_slice());
    for inside in [
        "198.51.100.1",
        "203.0.113.0",
        "203.0.113.255",
        "2001:db8:0:ffff::1",
    ] {
        assert!(proxies.contains(ip(inside)), "{inside}");
    }
    for outside in [
        "198.51.100.2",
        "203.0.114.0",
        "2001:db8:2::1",
        "2001:db8:1::6",
        "192.0.2.1",
    ] {
        assert!(!proxies.contains(ip(outside)), "{outside}");
    }
    assert!(proxies.contains(ip("::ffff:198.51.100.1")));
    assert!(trusted("::ffff:203.0.113.7").contains(ip("203.0.113.7")));
}

#[test]
fn prefix_edges_are_exact() {
    assert!(trusted("0.0.0.0/0").contains(ip("203.0.113.9")));
    assert!(!trusted("0.0.0.0/0").contains(ip("2001:db8::1")));
    assert!(trusted("::/0").contains(ip("2001:db8::1")));
    assert!(!trusted("::/0").contains(ip("203.0.113.9")));
    assert!(trusted("198.51.100.128/25").contains(ip("198.51.100.128")));
    assert!(!trusted("198.51.100.128/25").contains(ip("198.51.100.127")));
    assert!(trusted("198.51.100.77/24").contains(ip("198.51.100.1")));
    assert!(trusted("2001:db8::/127").contains(ip("2001:db8::1")));
    assert!(!trusted("2001:db8::/127").contains(ip("2001:db8::2")));
    assert_eq!(IpRange::parse("192.0.2.1"), IpRange::parse("192.0.2.1/32"));
    assert_eq!(
        IpRange::parse("2001:db8::1"),
        IpRange::parse("2001:db8::1/128")
    );
    assert_ne!(
        IpRange::parse("192.0.2.0/24"),
        IpRange::parse("192.0.2.0/25")
    );
}

#[test]
fn an_invalid_entry_is_named() {
    for entry in [
        "proxy.example.com",
        "198.51.100.1/33",
        "2001:db8::/129",
        "198.51.100.1/",
        "198.51.100.1/x",
        "/24",
        "198.51.100.1:80",
        "[2001:db8::1]",
        "198.51.100.300",
    ] {
        let error = settings(Some(&format!("192.0.2.1, {entry}"))).unwrap_err();
        let ConfigError::InvalidVar { var, value, reason } = &error else {
            panic!("expected ConfigError::InvalidVar, got {error:?}");
        };
        assert_eq!((*var, value.as_str()), ("APP_TRUSTED_PROXIES", entry));
        assert_eq!(reason, "must be an IP address or CIDR range");
        assert!(error.to_string().contains(entry), "{error}");
    }
}

#[test]
fn forwarded_entries_accept_ports_and_brackets() {
    let cases = [
        (" 203.0.113.9 ", Some("203.0.113.9")),
        ("203.0.113.9:8443", Some("203.0.113.9")),
        ("2001:db8::9", Some("2001:db8::9")),
        ("[2001:db8::9]", Some("2001:db8::9")),
        ("[2001:db8::9]:8443", Some("2001:db8::9")),
        ("unknown", None),
        ("", None),
        ("[203.0.113.9", None),
        ("2001:db8::9]", None),
        ("[garbage]", None),
        ("203.0.113.9:port", None),
    ];
    for (entry, expected) in cases {
        assert_eq!(forwarded_ip(entry), expected.map(ip), "{entry}");
    }
}

#[test]
fn an_untrusted_peer_is_the_client() {
    let proxies = trusted("198.51.100.1");
    let header = Some("203.0.113.9, 198.51.100.1");
    assert_eq!(
        client_ip(ip("192.0.2.4"), header, &proxies),
        ip("192.0.2.4")
    );
    let none = TrustedProxies::default();
    assert_eq!(
        client_ip(ip("198.51.100.1"), header, &none),
        ip("198.51.100.1")
    );
}

#[test]
fn a_trusted_peer_hands_over_to_the_first_untrusted_hop_from_the_right() {
    let proxies = trusted("198.51.100.1,198.51.100.2");
    let peer = ip("198.51.100.1");
    let chain = Some("192.0.2.66, 203.0.113.9, 198.51.100.2");
    assert_eq!(client_ip(peer, chain, &proxies), ip("203.0.113.9"));
    let bracketed = Some("[2001:db8::66]:1234, [2001:db8::9]:443, 198.51.100.2:80");
    assert_eq!(client_ip(peer, bracketed, &proxies), ip("2001:db8::9"));
    let garbage = Some("203.0.113.9, garbage, ,198.51.100.2");
    assert_eq!(client_ip(peer, garbage, &proxies), ip("203.0.113.9"));
}

#[test]
fn an_all_trusted_chain_falls_back_to_the_left_most_address() {
    let proxies = trusted("198.51.100.0/24");
    let peer = ip("198.51.100.1");
    let chain = Some("garbage, 198.51.100.7, 198.51.100.2");
    assert_eq!(client_ip(peer, chain, &proxies), ip("198.51.100.7"));
    assert_eq!(client_ip(peer, None, &proxies), peer);
    assert_eq!(client_ip(peer, Some(""), &proxies), peer);
    assert_eq!(client_ip(peer, Some("garbage, nonsense"), &proxies), peer);
}
