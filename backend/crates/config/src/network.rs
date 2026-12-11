use std::net::{IpAddr, SocketAddr};

use crate::ConfigError;

pub const TRUSTED_PROXIES_VAR: &str = "APP_TRUSTED_PROXIES";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpRange {
    network: IpAddr,
    prefix: u8,
}

impl IpRange {
    pub fn parse(entry: &str) -> Option<IpRange> {
        let (address, prefix) = match entry.split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (entry, None),
        };
        let network: IpAddr = address.parse().ok()?;
        let network = network.to_canonical();
        let max = max_prefix(network);
        let prefix = match prefix {
            Some(text) => text.parse::<u8>().ok().filter(|bits| *bits <= max)?,
            None => max,
        };
        Some(IpRange { network, prefix })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.network, ip.to_canonical()) {
            (IpAddr::V4(network), IpAddr::V4(ip)) => same_prefix(
                network.to_bits().into(),
                ip.to_bits().into(),
                32,
                self.prefix,
            ),
            (IpAddr::V6(network), IpAddr::V6(ip)) => {
                same_prefix(network.to_bits(), ip.to_bits(), 128, self.prefix)
            }
            _ => false,
        }
    }
}

fn max_prefix(ip: IpAddr) -> u8 {
    match ip {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    }
}

fn same_prefix(network: u128, ip: u128, width: u32, prefix: u8) -> bool {
    let host_bits = width - u32::from(prefix);
    let mask = u128::MAX.checked_shl(host_bits).unwrap_or(0);
    network & mask == ip & mask
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustedProxies(Vec<IpRange>);

impl TrustedProxies {
    pub fn parse(value: &str) -> Result<TrustedProxies, ConfigError> {
        let mut ranges = Vec::new();
        for entry in value.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            let range = IpRange::parse(entry).ok_or_else(|| ConfigError::InvalidVar {
                var: TRUSTED_PROXIES_VAR,
                value: entry.to_string(),
                reason: "must be an IP address or CIDR range".into(),
            })?;
            ranges.push(range);
        }
        Ok(TrustedProxies(ranges))
    }

    pub fn from_lookup(
        lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Result<TrustedProxies, ConfigError> {
        lookup(TRUSTED_PROXIES_VAR)
            .map_or_else(|| Ok(TrustedProxies::default()), |v| Self::parse(&v))
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        self.0.iter().any(|range| range.contains(ip))
    }

    pub fn ranges(&self) -> &[IpRange] {
        &self.0
    }
}

pub fn forwarded_ip(entry: &str) -> Option<IpAddr> {
    let entry = entry.trim();
    if let Ok(ip) = entry.parse::<IpAddr>() {
        return Some(ip);
    }
    if let Ok(socket) = entry.parse::<SocketAddr>() {
        return Some(socket.ip());
    }
    entry
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .and_then(|inner| inner.parse::<IpAddr>().ok())
}

pub fn client_ip(peer: IpAddr, x_forwarded_for: Option<&str>, trusted: &TrustedProxies) -> IpAddr {
    if !trusted.contains(peer) {
        return peer;
    }
    let chain: Vec<IpAddr> = x_forwarded_for
        .map(|header| header.split(',').filter_map(forwarded_ip).collect())
        .unwrap_or_default();
    chain
        .iter()
        .rev()
        .find(|ip| !trusted.contains(**ip))
        .or(chain.first())
        .copied()
        .unwrap_or(peer)
}
