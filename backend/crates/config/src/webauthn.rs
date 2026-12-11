use crate::ConfigError;

pub const PUBLIC_ORIGIN_VAR: &str = "APP_PUBLIC_ORIGIN";
pub const RP_ID_VAR: &str = "APP_WEBAUTHN_RP_ID";
const LOCAL_HOSTS: [&str; 2] = ["localhost", "127.0.0.1"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebauthnSettings {
    pub origin: String,
    pub rp_id: String,
    pub rp_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Origin {
    secure: bool,
    host: String,
    port: Option<u16>,
}

impl Origin {
    fn text(&self) -> String {
        let scheme = if self.secure { "https" } else { "http" };
        match self.port {
            Some(port) => format!("{scheme}://{}:{port}", self.host),
            None => format!("{scheme}://{}", self.host),
        }
    }
}

fn is_label(label: &str) -> bool {
    (1..=63).contains(&label.len())
        && label
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !label.starts_with('-')
        && !label.ends_with('-')
}

fn is_host(host: &str) -> bool {
    host.len() <= 253 && host.split('.').all(is_label)
}

fn split_port(authority: &str) -> Option<(&str, Option<u16>)> {
    match authority.split_once(':') {
        None => Some((authority, None)),
        Some((host, port)) => {
            let digits = !port.is_empty() && port.chars().all(|c| c.is_ascii_digit());
            let port = port.parse::<u16>().ok().filter(|p| digits && *p > 0)?;
            Some((host, Some(port)))
        }
    }
}

fn parse_origin(value: &str) -> Option<Origin> {
    let value = value.to_ascii_lowercase();
    let (secure, authority) = match value.split_once("://")? {
        ("https", rest) => (true, rest),
        ("http", rest) => (false, rest),
        _ => return None,
    };
    let (host, port) = split_port(authority)?;
    let host = host.to_string();
    let allowed = if secure {
        is_host(&host)
    } else {
        LOCAL_HOSTS.contains(&host.as_str())
    };
    allowed.then_some(Origin { secure, host, port })
}

fn rp_id_fits(rp_id: &str, host: &str) -> bool {
    if rp_id == host {
        return true;
    }
    rp_id.contains('.') && is_host(rp_id) && host.ends_with(&format!(".{rp_id}"))
}

fn invalid(var: &'static str, value: String, reason: &str) -> ConfigError {
    ConfigError::InvalidVar {
        var,
        value,
        reason: reason.into(),
    }
}

impl WebauthnSettings {
    pub fn parse(
        origin: &str,
        rp_id: Option<&str>,
        rp_name: &str,
    ) -> Result<WebauthnSettings, ConfigError> {
        let parsed = parse_origin(origin.trim()).ok_or_else(|| {
            invalid(
                PUBLIC_ORIGIN_VAR,
                origin.to_string(),
                "must be an https origin without a path (http only for localhost or 127.0.0.1)",
            )
        })?;
        let rp_id = match rp_id.map(str::trim).filter(|id| !id.is_empty()) {
            None => parsed.host.clone(),
            Some(id) if rp_id_fits(&id.to_ascii_lowercase(), &parsed.host) => {
                id.to_ascii_lowercase()
            }
            Some(id) => {
                return Err(invalid(
                    RP_ID_VAR,
                    id.to_string(),
                    "must equal the origin's host or be a registrable suffix of it",
                ));
            }
        };
        Ok(WebauthnSettings {
            origin: parsed.text(),
            rp_id,
            rp_name: rp_name.to_string(),
        })
    }

    pub fn from_lookup(
        lookup: &dyn Fn(&str) -> Option<String>,
        rp_name: &str,
    ) -> Result<Option<WebauthnSettings>, ConfigError> {
        let Some(origin) = lookup(PUBLIC_ORIGIN_VAR).filter(|v| !v.trim().is_empty()) else {
            return Ok(None);
        };
        let rp_id = lookup(RP_ID_VAR);
        Self::parse(&origin, rp_id.as_deref(), rp_name).map(Some)
    }
}
