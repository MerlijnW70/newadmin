use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::ConfigError;
use crate::settings::ranged;

pub const MODE_VAR: &str = "APP_PEPPOL_MODE";
pub const DIR_VAR: &str = "APP_PEPPOL_DIR";
pub const POLL_SECS_VAR: &str = "APP_PEPPOL_POLL_SECS";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum PeppolSettings {
    #[default]
    Disabled,
    File(PathBuf),
}

fn invalid(var: &'static str, value: &str, reason: &str) -> ConfigError {
    ConfigError::InvalidVar {
        var,
        value: value.to_string(),
        reason: reason.to_string(),
    }
}

fn existing_dir(lookup: &dyn Fn(&str) -> Option<String>) -> Result<PathBuf, ConfigError> {
    let value = lookup(DIR_VAR).unwrap_or_default();
    if value.is_empty() {
        let reason = "is required when APP_PEPPOL_MODE is file";
        return Err(invalid(DIR_VAR, &value, reason));
    }
    if !Path::new(&value).is_dir() {
        return Err(invalid(DIR_VAR, &value, "must be an existing directory"));
    }
    Ok(PathBuf::from(value))
}

impl PeppolSettings {
    pub fn from_lookup(
        lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Result<PeppolSettings, ConfigError> {
        match lookup(MODE_VAR).as_deref() {
            None | Some("disabled") => Ok(PeppolSettings::Disabled),
            Some("file") => existing_dir(lookup).map(PeppolSettings::File),
            Some(other) => Err(invalid(MODE_VAR, other, "must be disabled or file")),
        }
    }
}

pub fn poll_interval(lookup: &dyn Fn(&str) -> Option<String>) -> Result<Duration, ConfigError> {
    let secs = ranged(lookup, POLL_SECS_VAR, 60, 5, 3600)?;
    Ok(Duration::from_secs(secs))
}
