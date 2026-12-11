use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use axum::extract::ConnectInfo;
use axum::http::HeaderMap;
use axum::http::header::USER_AGENT;
use config::TrustedProxies;

pub const FORWARDED_FOR: &str = "x-forwarded-for";

pub fn forwarded_for(headers: &HeaderMap) -> Option<String> {
    let values: Vec<&str> = headers
        .get_all(FORWARDED_FOR)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect();
    (!values.is_empty()).then(|| values.join(","))
}

pub fn client_ip(
    connect: Option<ConnectInfo<SocketAddr>>,
    headers: &HeaderMap,
    trusted: &TrustedProxies,
) -> IpAddr {
    let peer = connect.map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), |ConnectInfo(addr)| {
        addr.ip()
    });
    config::client_ip(peer, forwarded_for(headers).as_deref(), trusted)
}

pub fn user_agent(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(USER_AGENT)
        .and_then(|value| value.to_str().ok())
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.append(*name, HeaderValue::from_static(value));
        }
        headers
    }

    fn peer(text: &str) -> Option<ConnectInfo<SocketAddr>> {
        Some(ConnectInfo(text.parse().unwrap()))
    }

    #[test]
    fn the_peer_is_used_without_trusted_proxies() {
        let map = headers(&[(FORWARDED_FOR, "203.0.113.9")]);
        let none = TrustedProxies::default();
        let ip = client_ip(peer("198.51.100.1:443"), &map, &none);
        assert_eq!(ip, IpAddr::from([198, 51, 100, 1]));
        let unspecified = client_ip(None, &map, &none);
        assert_eq!(unspecified, IpAddr::from([0, 0, 0, 0]));
    }

    #[test]
    fn every_forwarded_header_is_joined_in_order() {
        let map = headers(&[
            (FORWARDED_FOR, "203.0.113.9"),
            (FORWARDED_FOR, "198.51.100.2"),
        ]);
        let joined = forwarded_for(&map);
        assert_eq!(joined.as_deref(), Some("203.0.113.9,198.51.100.2"));
        assert_eq!(forwarded_for(&HeaderMap::new()), None);
        let trusted = TrustedProxies::parse("198.51.100.0/24").unwrap();
        let ip = client_ip(peer("198.51.100.1:443"), &map, &trusted);
        assert_eq!(ip, IpAddr::from([203, 0, 113, 9]));
    }

    #[test]
    fn the_user_agent_is_read_when_it_is_text() {
        let map = headers(&[("user-agent", "Mozilla/5.0")]);
        assert_eq!(user_agent(&map), Some("Mozilla/5.0"));
        assert_eq!(user_agent(&HeaderMap::new()), None);
        let mut binary = HeaderMap::new();
        binary.insert(USER_AGENT, HeaderValue::from_bytes(b"\xff").unwrap());
        assert_eq!(user_agent(&binary), None);
    }
}
