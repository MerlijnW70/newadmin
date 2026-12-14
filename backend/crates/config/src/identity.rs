use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::ConfigError;

pub const IDENTITY_FILE_VAR: &str = "APP_IDENTITY_FILE";
pub const IDENTITY_FILE_NAME: &str = "app.toml";
const MAX_PARENT_DIRS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppIdentity {
    pub name: String,
    pub slug: String,
}

#[derive(Deserialize)]
struct IdentityFile {
    app: RawIdentity,
}

#[derive(Deserialize)]
struct RawIdentity {
    name: String,
    slug: String,
}

pub fn parse_identity(text: &str, path: &Path) -> Result<AppIdentity, ConfigError> {
    let file: IdentityFile = toml::from_str(text).map_err(|error| ConfigError::IdentityParse {
        path: path.to_path_buf(),
        message: error.message().to_string(),
    })?;
    let name = file.app.name.trim().to_string();
    let name_len = name.chars().count();
    if name_len == 0 || name_len > 60 {
        return Err(ConfigError::InvalidName {
            path: path.to_path_buf(),
        });
    }
    if !is_valid_slug(&file.app.slug) {
        return Err(ConfigError::InvalidSlug {
            path: path.to_path_buf(),
            slug: file.app.slug,
        });
    }
    Ok(AppIdentity {
        name,
        slug: file.app.slug,
    })
}

fn is_valid_slug(slug: &str) -> bool {
    let mut chars = slug.chars();
    let starts_with_letter = chars.next().is_some_and(|c| c.is_ascii_lowercase());
    let rest_valid = chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    starts_with_letter && rest_valid && (2..=40).contains(&slug.len())
}

pub fn find_identity_file(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .take(MAX_PARENT_DIRS + 1)
        .map(|dir| dir.join(IDENTITY_FILE_NAME))
        .find(|candidate| candidate.is_file())
}

pub fn load_identity(
    lookup: &dyn Fn(&str) -> Option<String>,
    cwd: &Path,
) -> Result<AppIdentity, ConfigError> {
    let path = match lookup(IDENTITY_FILE_VAR) {
        Some(value) => PathBuf::from(value),
        None => find_identity_file(cwd).ok_or_else(|| ConfigError::IdentityNotFound {
            start: cwd.to_path_buf(),
        })?,
    };
    let text = std::fs::read_to_string(&path).map_err(|source| ConfigError::IdentityRead {
        path: path.clone(),
        source,
    })?;
    parse_identity(&text, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(name: &str, slug: &str) -> Result<AppIdentity, ConfigError> {
        let text = format!("[app]\nname = {name:?}\nslug = {slug:?}\n");
        parse_identity(&text, Path::new("test/app.toml"))
    }

    fn temp_tree(label: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("config-identity-{label}-{}", std::process::id()));
        if root.exists() {
            std::fs::remove_dir_all(&root).unwrap();
        }
        std::fs::create_dir_all(root.join("a/b/c/d")).unwrap();
        root
    }

    const VALID: &str = "[app]\nname = \"Tree App\"\nslug = \"tree-app\"\n";

    #[test]
    fn parses_a_valid_identity_and_trims_the_name() {
        let identity = parse("  Test App  ", "test-app").unwrap();
        assert_eq!(
            identity,
            AppIdentity {
                name: "Test App".into(),
                slug: "test-app".into(),
            }
        );
    }

    #[test]
    fn accepts_names_of_one_to_sixty_characters() {
        assert_eq!(parse("A", "ab").unwrap().name, "A");
        let sixty = "é".repeat(60);
        assert_eq!(parse(&sixty, "ab").unwrap().name, sixty);
    }

    #[test]
    fn rejects_empty_and_too_long_names() {
        for name in ["", "   ", &"x".repeat(61)] {
            let error = parse(name, "test-app").unwrap_err();
            assert!(matches!(error, ConfigError::InvalidName { .. }), "{name:?}");
            assert!(error.to_string().contains("test/app.toml"));
        }
    }

    #[test]
    fn accepts_valid_slugs() {
        let forty = format!("a{}", "b".repeat(39));
        for slug in ["ab", "a1", "a-", "z-9-x", forty.as_str()] {
            assert_eq!(parse("App", slug).unwrap().slug, slug);
        }
    }

    #[test]
    fn rejects_invalid_slugs() {
        let forty_one = format!("a{}", "b".repeat(40));
        for slug in [
            "",
            "a",
            "1ab",
            "-ab",
            "Ab",
            "aB",
            "a_b",
            "a b",
            "aé",
            forty_one.as_str(),
        ] {
            let error = parse("App", slug).unwrap_err();
            assert!(
                matches!(&error, ConfigError::InvalidSlug { slug: s, .. } if s == slug),
                "{slug:?}"
            );
        }
    }

    #[test]
    fn rejects_malformed_toml_and_missing_fields() {
        for text in ["not toml", "[app]\nname = \"App\"\n", "[other]\n"] {
            let error = parse_identity(text, Path::new("bad.toml")).unwrap_err();
            assert!(matches!(error, ConfigError::IdentityParse { .. }), "{text}");
            assert!(error.to_string().contains("bad.toml"));
        }
    }

    #[test]
    fn finds_the_file_in_the_start_directory_and_up_to_three_parents() {
        let root = temp_tree("found");
        std::fs::write(root.join("a/app.toml"), VALID).unwrap();
        assert_eq!(
            find_identity_file(&root.join("a/b/c/d")),
            Some(root.join("a").join(IDENTITY_FILE_NAME))
        );
        assert_eq!(
            find_identity_file(&root.join("a")),
            Some(root.join("a").join(IDENTITY_FILE_NAME))
        );
        let identity = load_identity(&|_| None, &root.join("a/b/c/d")).unwrap();
        assert_eq!(identity.slug, "tree-app");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn does_not_search_beyond_three_parents() {
        let root = temp_tree("too-deep");
        std::fs::write(root.join("app.toml"), VALID).unwrap();
        assert_eq!(find_identity_file(&root.join("a/b/c/d")), None);
        let error = load_identity(&|_| None, &root.join("a/b/c/d")).unwrap_err();
        assert!(matches!(error, ConfigError::IdentityNotFound { .. }));
        assert!(error.to_string().contains("app.toml"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn ignores_a_directory_named_like_the_file() {
        let root = temp_tree("dir");
        std::fs::create_dir_all(root.join("a/b/app.toml")).unwrap();
        assert_eq!(find_identity_file(&root.join("a/b")), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_identity_file_variable_overrides_the_search() {
        let root = temp_tree("override");
        let custom = root.join("custom.toml");
        std::fs::write(&custom, VALID).unwrap();
        let value = custom.to_string_lossy().to_string();
        let lookup = move |name: &str| (name == IDENTITY_FILE_VAR).then(|| value.clone());
        let identity = load_identity(&lookup, &root.join("a/b/c/d")).unwrap();
        assert_eq!(identity.name, "Tree App");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_missing_identity_file_names_the_path() {
        let lookup = |name: &str| (name == IDENTITY_FILE_VAR).then(|| "missing-x.toml".to_string());
        let error = load_identity(&lookup, Path::new(".")).unwrap_err();
        assert!(matches!(error, ConfigError::IdentityRead { .. }));
        assert!(error.to_string().contains("missing-x.toml"));
    }
}
