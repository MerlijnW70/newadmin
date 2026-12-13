pub mod ai;
pub mod breach;
pub mod identity;
pub mod mail;
pub mod mcp;
pub mod network;
pub mod oauth;
pub mod outbox;
pub mod peppol;
pub mod secrets;
pub mod settings;
pub mod web;
pub mod webauthn;

use std::path::PathBuf;

pub use ai::{AiSettings, SecretKey};
pub use identity::AppIdentity;
pub use mail::{MailSettings, SmtpCredentials, SmtpSettings, SmtpTls};
pub use mcp::McpSettings;
pub use network::{IpRange, TrustedProxies, client_ip};
pub use oauth::{OauthIssuer, OauthSettings};
pub use outbox::OutboxSettings;
pub use peppol::PeppolSettings;
pub use secrets::DataKey;
pub use settings::{Environment, SecretUrl, Settings};
pub use web::WebSettings;
pub use webauthn::WebauthnSettings;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot determine the current directory: {source}")]
    CurrentDir { source: std::io::Error },
    #[error(
        "app.toml not found in {} or its 3 parent directories; set APP_IDENTITY_FILE",
        start.display()
    )]
    IdentityNotFound { start: PathBuf },
    #[error("cannot read identity file {}: {source}", path.display())]
    IdentityRead {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid identity file {}: {message}", path.display())]
    IdentityParse { path: PathBuf, message: String },
    #[error("invalid app.name in {}: must be 1-60 characters", path.display())]
    InvalidName { path: PathBuf },
    #[error(
        "invalid app.slug {slug:?} in {}: must match ^[a-z][a-z0-9-]{{1,39}}$",
        path.display()
    )]
    InvalidSlug { path: PathBuf, slug: String },
    #[error("invalid {var}={value:?}: {reason}")]
    InvalidVar {
        var: &'static str,
        value: String,
        reason: String,
    },
}

pub fn load() -> Result<(AppIdentity, Settings), ConfigError> {
    let lookup = |name: &str| std::env::var(name).ok();
    let cwd = std::env::current_dir().map_err(|source| ConfigError::CurrentDir { source })?;
    let identity = identity::load_identity(&lookup, &cwd)?;
    let mut settings = Settings::from_lookup(&lookup)?;
    settings.webauthn = WebauthnSettings::from_lookup(&lookup, &identity.name)?;
    Ok((identity, settings))
}

#[cfg(test)]
mod tests {
    #[test]
    fn load_finds_the_repository_identity() {
        let (identity, settings) = super::load().unwrap();
        assert!(!identity.name.is_empty());
        assert!(!identity.slug.is_empty());
        assert!(settings.body_limit_bytes >= 1024);
    }
}
