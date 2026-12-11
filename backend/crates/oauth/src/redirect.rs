pub const LOOPBACK_HOSTS: [&str; 3] = ["127.0.0.1", "[::1]", "localhost"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedirectUri {
    pub loopback: bool,
    pub host: String,
    pub port: Option<u16>,
    pub tail: String,
}

fn is_host_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '.'
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.chars().all(is_host_char)
        && host.split('.').all(|label| !label.is_empty())
}

fn split_port(authority: &str) -> Option<(&str, Option<u16>)> {
    let split = match authority.strip_prefix('[') {
        Some(rest) => rest.find(']')? + 2,
        None => authority.find(':').unwrap_or(authority.len()),
    };
    let (host, port) = authority.split_at(split);
    if port.is_empty() {
        return Some((host, None));
    }
    let digits = port.strip_prefix(':')?;
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let number = digits.parse::<u16>().ok().filter(|number| *number > 0)?;
    Some((host, Some(number)))
}

pub fn parse_redirect(uri: &str) -> Option<RedirectUri> {
    let forbidden = |c: char| c == '#' || c == '*' || c == '\\' || c.is_whitespace();
    if uri.chars().any(|c| forbidden(c) || c.is_control()) {
        return None;
    }
    let (loopback, rest) = match (uri.strip_prefix("https://"), uri.strip_prefix("http://")) {
        (Some(rest), _) => (false, rest),
        (None, Some(rest)) => (true, rest),
        (None, None) => return None,
    };
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.contains('@') {
        return None;
    }
    let (host, port) = split_port(authority)?;
    let allowed = if loopback {
        LOOPBACK_HOSTS.contains(&host)
    } else {
        valid_host(host)
    };
    allowed.then(|| RedirectUri {
        loopback,
        host: host.to_string(),
        port,
        tail: tail.to_string(),
    })
}

pub fn redirect_allowed(registered: &[String], presented: &str) -> bool {
    let Some(asked) = parse_redirect(presented) else {
        return false;
    };
    registered.iter().any(|uri| {
        uri == presented
            || parse_redirect(uri).is_some_and(|known| {
                known.loopback
                    && asked.loopback
                    && known.host == asked.host
                    && known.tail == asked.tail
            })
    })
}

pub fn redirect_host(uri: &str) -> Option<String> {
    parse_redirect(uri).map(|parsed| parsed.host)
}

fn is_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
}

pub fn encode_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if is_unreserved(byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub fn with_params(uri: &str, params: &[(&str, &str)]) -> String {
    let query: Vec<String> = params
        .iter()
        .map(|(name, value)| format!("{name}={}", encode_component(value)))
        .collect();
    let separator = if uri.contains('?') { '&' } else { '?' };
    format!("{uri}{separator}{}", query.join("&"))
}
