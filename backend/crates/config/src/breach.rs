use std::path::PathBuf;

pub const BREACHED_PASSWORDS_VAR: &str = "APP_BREACHED_PASSWORDS_FILE";

pub fn breached_passwords(lookup: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    lookup(BREACHED_PASSWORDS_VAR)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}
