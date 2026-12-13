use std::path::PathBuf;

pub const DIST_DIR_VAR: &str = "APP_WEB_DIST_DIR";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebSettings {
    pub dist_dir: Option<PathBuf>,
}

impl WebSettings {
    pub fn from_lookup(lookup: &dyn Fn(&str) -> Option<String>) -> WebSettings {
        let dist_dir = lookup(DIST_DIR_VAR)
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        WebSettings { dist_dir }
    }
}
