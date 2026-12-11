use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::ConfigError;

pub const DATA_KEY_VAR: &str = "APP_DATA_KEY";
pub const DATA_KEY_BYTES: usize = 32;

#[derive(Clone, PartialEq, Eq)]
pub struct DataKey([u8; DATA_KEY_BYTES]);

impl DataKey {
    pub fn new(bytes: [u8; DATA_KEY_BYTES]) -> DataKey {
        DataKey(bytes)
    }

    pub fn expose(&self) -> &[u8; DATA_KEY_BYTES] {
        &self.0
    }

    pub fn parse(value: &str) -> Result<DataKey, ConfigError> {
        let invalid = |reason: &str| ConfigError::InvalidVar {
            var: DATA_KEY_VAR,
            value: "***".into(),
            reason: reason.into(),
        };
        let bytes = STANDARD
            .decode(value.trim())
            .map_err(|_| invalid("must be base64"))?;
        let bytes = bytes
            .try_into()
            .map_err(|_| invalid("must decode to exactly 32 bytes"))?;
        Ok(DataKey(bytes))
    }

    pub fn from_lookup(
        lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Option<DataKey>, ConfigError> {
        lookup(DATA_KEY_VAR)
            .filter(|value| !value.trim().is_empty())
            .map(|value| DataKey::parse(&value))
            .transpose()
    }
}

impl fmt::Debug for DataKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DataKey(***)")
    }
}
