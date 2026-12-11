use std::time::Duration;

use crate::ConfigError;
use crate::settings::ranged;

pub const POLL_MS_VAR: &str = "APP_OUTBOX_POLL_MS";
pub const MAX_ATTEMPTS_VAR: &str = "APP_OUTBOX_MAX_ATTEMPTS";
pub const LEASE_SECS_VAR: &str = "APP_OUTBOX_LEASE_SECS";
pub const BATCH_VAR: &str = "APP_OUTBOX_BATCH";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutboxSettings {
    pub poll: Duration,
    pub max_attempts: u32,
    pub lease: Duration,
    pub batch: u32,
}

impl Default for OutboxSettings {
    fn default() -> OutboxSettings {
        OutboxSettings {
            poll: Duration::from_millis(1000),
            max_attempts: 8,
            lease: Duration::from_secs(60),
            batch: 50,
        }
    }
}

impl OutboxSettings {
    pub fn from_lookup(
        lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Result<OutboxSettings, ConfigError> {
        let poll = ranged(lookup, POLL_MS_VAR, 1000, 100, 60_000)?;
        let max_attempts = ranged(lookup, MAX_ATTEMPTS_VAR, 8, 1, 50)?;
        let lease = ranged(lookup, LEASE_SECS_VAR, 60, 5, 3600)?;
        let batch = ranged(lookup, BATCH_VAR, 50, 1, 500)?;
        Ok(OutboxSettings {
            poll: Duration::from_millis(poll),
            max_attempts: max_attempts as u32,
            lease: Duration::from_secs(lease),
            batch: batch as u32,
        })
    }
}
