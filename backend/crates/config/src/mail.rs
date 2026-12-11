use std::fmt;
use std::path::{Path, PathBuf};

use crate::ConfigError;

pub const MODE_VAR: &str = "APP_MAIL_MODE";
pub const DIR_VAR: &str = "APP_MAIL_DIR";
pub const FROM_VAR: &str = "APP_MAIL_FROM";
pub const HOST_VAR: &str = "APP_SMTP_HOST";
pub const PORT_VAR: &str = "APP_SMTP_PORT";
pub const TLS_VAR: &str = "APP_SMTP_TLS";
pub const USERNAME_VAR: &str = "APP_SMTP_USERNAME";
pub const PASSWORD_VAR: &str = "APP_SMTP_PASSWORD";
pub const DEFAULT_PORT: u16 = 587;
pub const REDACTED: &str = "***";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SmtpTls {
    #[default]
    StartTls,
    Tls,
}

#[derive(Clone, PartialEq, Eq)]
pub struct SmtpCredentials {
    username: String,
    password: String,
}

impl SmtpCredentials {
    pub fn new(username: String, password: String) -> SmtpCredentials {
        SmtpCredentials { username, password }
    }

    pub fn username(&self) -> &str {
        &self.username
    }

    pub fn password(&self) -> &str {
        &self.password
    }
}

impl fmt::Debug for SmtpCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SmtpCredentials(***)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmtpSettings {
    pub from: String,
    pub host: String,
    pub port: u16,
    pub tls: SmtpTls,
    pub credentials: Option<SmtpCredentials>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum MailSettings {
    #[default]
    Disabled,
    File {
        dir: PathBuf,
        from: String,
    },
    Smtp(SmtpSettings),
}

type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

fn invalid_var(
    var: &'static str,
    value: impl Into<String>,
    reason: impl Into<String>,
) -> ConfigError {
    ConfigError::InvalidVar {
        var,
        value: value.into(),
        reason: reason.into(),
    }
}

pub fn single_address(value: &str) -> bool {
    let forbidden = |c: char| c.is_whitespace() || c.is_control() || "<>,;\"()[]\\".contains(c);
    match value.split_once('@') {
        Some((local, domain)) => {
            !local.is_empty()
                && !domain.is_empty()
                && !domain.contains('@')
                && !value.contains(forbidden)
        }
        None => false,
    }
}

fn required(lookup: Lookup<'_>, var: &'static str, mode: &str) -> Result<String, ConfigError> {
    let value = lookup(var).unwrap_or_default();
    if value.trim().is_empty() {
        let reason = format!("is required when {MODE_VAR} is {mode}");
        return Err(invalid_var(var, value, reason));
    }
    Ok(value)
}

fn sender(lookup: Lookup<'_>, mode: &str) -> Result<String, ConfigError> {
    let value = required(lookup, FROM_VAR, mode)?;
    if !single_address(&value) {
        return Err(invalid_var(FROM_VAR, value, "must be one email address"));
    }
    Ok(value)
}

fn existing_dir(lookup: Lookup<'_>) -> Result<PathBuf, ConfigError> {
    let value = required(lookup, DIR_VAR, "file")?;
    if !Path::new(&value).is_dir() {
        return Err(invalid_var(DIR_VAR, value, "must be an existing directory"));
    }
    Ok(PathBuf::from(value))
}

fn secret(lookup: Lookup<'_>, var: &str) -> Option<String> {
    lookup(var).filter(|value| !value.trim().is_empty())
}

fn credentials(lookup: Lookup<'_>) -> Result<Option<SmtpCredentials>, ConfigError> {
    let reason = format!("{USERNAME_VAR} and {PASSWORD_VAR} must be set together");
    match (secret(lookup, USERNAME_VAR), secret(lookup, PASSWORD_VAR)) {
        (Some(username), Some(password)) => Ok(Some(SmtpCredentials::new(username, password))),
        (None, None) => Ok(None),
        (Some(_), None) => Err(invalid_var(PASSWORD_VAR, REDACTED, reason)),
        (None, Some(_)) => Err(invalid_var(USERNAME_VAR, REDACTED, reason)),
    }
}

fn tls(lookup: Lookup<'_>) -> Result<SmtpTls, ConfigError> {
    match lookup(TLS_VAR).as_deref() {
        None | Some("starttls") => Ok(SmtpTls::StartTls),
        Some("tls") => Ok(SmtpTls::Tls),
        Some(other) => Err(invalid_var(TLS_VAR, other, "must be starttls or tls")),
    }
}

fn port(lookup: Lookup<'_>) -> Result<u16, ConfigError> {
    let Some(value) = lookup(PORT_VAR) else {
        return Ok(DEFAULT_PORT);
    };
    match value.parse::<u16>() {
        Ok(port) if port > 0 => Ok(port),
        _ => Err(invalid_var(
            PORT_VAR,
            value,
            "must be a whole number from 1 to 65535",
        )),
    }
}

fn smtp(lookup: Lookup<'_>) -> Result<SmtpSettings, ConfigError> {
    let from = sender(lookup, "smtp")?;
    let host = required(lookup, HOST_VAR, "smtp")?;
    Ok(SmtpSettings {
        from,
        host,
        port: port(lookup)?,
        tls: tls(lookup)?,
        credentials: credentials(lookup)?,
    })
}

impl MailSettings {
    pub fn from_lookup(lookup: Lookup<'_>) -> Result<MailSettings, ConfigError> {
        match lookup(MODE_VAR).as_deref() {
            None | Some("disabled") => Ok(MailSettings::Disabled),
            Some("file") => Ok(MailSettings::File {
                dir: existing_dir(lookup)?,
                from: sender(lookup, "file")?,
            }),
            Some("smtp") => smtp(lookup).map(MailSettings::Smtp),
            Some(other) => Err(invalid_var(
                MODE_VAR,
                other,
                "must be disabled, file or smtp",
            )),
        }
    }

    pub fn from_address(&self) -> Option<&str> {
        match self {
            MailSettings::Disabled => None,
            MailSettings::File { from, .. } => Some(from),
            MailSettings::Smtp(smtp) => Some(&smtp.from),
        }
    }
}
