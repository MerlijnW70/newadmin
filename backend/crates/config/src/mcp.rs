use crate::ConfigError;
use crate::settings::ranged;

pub const CALLS_PER_MINUTE_VAR: &str = "APP_MCP_CALLS_PER_MINUTE";
pub const ALLOWED_ORIGINS_VAR: &str = "APP_MCP_ALLOWED_ORIGINS";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpSettings {
    pub calls_per_minute: u32,
    pub allowed_origins: Vec<String>,
}

impl Default for McpSettings {
    fn default() -> McpSettings {
        McpSettings {
            calls_per_minute: 120,
            allowed_origins: Vec::new(),
        }
    }
}

impl McpSettings {
    pub fn from_lookup(
        lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Result<McpSettings, ConfigError> {
        let calls_per_minute = ranged(lookup, CALLS_PER_MINUTE_VAR, 120, 1, 10_000)?;
        let allowed_origins = lookup(ALLOWED_ORIGINS_VAR)
            .map(|value| {
                value
                    .split(',')
                    .map(str::trim)
                    .filter(|origin| !origin.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        Ok(McpSettings {
            calls_per_minute: calls_per_minute as u32,
            allowed_origins,
        })
    }
}
