use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const SHARED: [&str; 0] = [];

#[derive(Debug, PartialEq, Eq)]
struct Declared {
    krate: String,
    file: String,
    name: String,
    code: String,
}

fn rust_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            found.extend(rust_files(&path)?);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
    Ok(found)
}

fn production(source: &str) -> &str {
    source.split("#[cfg(test)]").next().unwrap_or_default()
}

fn declaration(line: &str) -> Option<(String, String)> {
    let rest = line.trim().strip_prefix("pub const ")?;
    let (name, rest) = rest.split_once(": Code = Code::new(\"")?;
    let code = rest.strip_suffix("\");")?;
    let named = name
        .chars()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    (named && !name.is_empty() && !code.contains('"')).then(|| (name.to_string(), code.to_string()))
}

fn snake_case(code: &str) -> bool {
    let mut chars = code.chars();
    let first = chars.next().is_some_and(|c| c.is_ascii_lowercase());
    first && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn scan(crates: &Path) -> io::Result<(Vec<Declared>, Vec<String>)> {
    let mut declared = Vec::new();
    let mut stray = Vec::new();
    for entry in fs::read_dir(crates)? {
        let root = entry?.path();
        let krate = root
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let src = root.join("src");
        if !src.is_dir() {
            continue;
        }
        for file in rust_files(&src)? {
            let source = fs::read_to_string(&file)?;
            for line in production(&source)
                .lines()
                .filter(|l| l.contains("Code::new("))
            {
                match declaration(line) {
                    Some((name, code)) => declared.push(Declared {
                        krate: krate.clone(),
                        file: file.display().to_string(),
                        name,
                        code,
                    }),
                    None => stray.push(format!("{}: {}", file.display(), line.trim())),
                }
            }
        }
    }
    Ok((declared, stray))
}

fn duplicates(declared: &[Declared]) -> Vec<String> {
    let mut by_code: BTreeMap<&str, Vec<&Declared>> = BTreeMap::new();
    for entry in declared {
        by_code.entry(&entry.code).or_default().push(entry);
    }
    by_code
        .into_iter()
        .filter(|(code, found)| found.len() > 1 && !SHARED.contains(code))
        .map(|(code, found)| {
            let places: Vec<String> = found
                .iter()
                .map(|d| format!("{}::{}", d.krate, d.name))
                .collect();
            format!("{code}: {}", places.join(", "))
        })
        .collect()
}

fn workspace() -> io::Result<(Vec<Declared>, Vec<String>)> {
    let dir = std::env::var("CARGO_MANIFEST_DIR").map_err(|_| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "CARGO_MANIFEST_DIR is not set; run this test with cargo test",
        )
    })?;
    scan(&PathBuf::from(dir).join(".."))
}

#[test]
fn every_code_is_a_const_item_with_a_literal() {
    let (declared, stray) = workspace().unwrap();
    assert_eq!(stray, Vec::<String>::new());
    assert!(declared.len() > 200, "{}", declared.len());
    assert!(
        declared
            .iter()
            .any(|d| d.krate == "kernel" && d.code == "not_found")
    );
    assert!(
        declared
            .iter()
            .any(|d| d.krate == "inbox" && d.code == "inbox_check_iban")
    );
}

#[test]
fn every_registered_code_is_lowercase_snake_case() {
    let (declared, _) = workspace().unwrap();
    let bad: Vec<&Declared> = declared.iter().filter(|d| !snake_case(&d.code)).collect();
    assert_eq!(bad, Vec::<&Declared>::new());
}

#[test]
fn every_code_string_is_declared_once_in_the_workspace() {
    let (declared, _) = workspace().unwrap();
    assert_eq!(duplicates(&declared), Vec::<String>::new());
}

#[test]
fn the_checks_reject_what_they_must() {
    let ok = "pub const NOT_FOUND: Code = Code::new(\"not_found\");";
    assert_eq!(
        declaration(ok),
        Some(("NOT_FOUND".into(), "not_found".into()))
    );
    for bad in [
        "const NOT_FOUND: Code = Code::new(\"not_found\");",
        "pub const Not: Code = Code::new(\"not_found\");",
        "pub const : Code = Code::new(\"not_found\");",
        "pub const A: Code = Code::new(NAME);",
        "pub const A: Code = Code::new(\"a\")",
        "let a = Code::new(\"a\");",
    ] {
        assert_eq!(declaration(bad), None, "{bad}");
    }
    assert!(snake_case("a") && snake_case("a_1") && snake_case("inbox_check_iban"));
    for bad in ["", "_a", "1a", "A", "a-b", "a:b", "a b"] {
        assert!(!snake_case(bad), "{bad}");
    }
    assert_eq!(production("a\n#[cfg(test)]\nb"), "a\n");
    let entry = |krate: &str, code: &str| Declared {
        krate: krate.into(),
        file: String::new(),
        name: code.to_uppercase(),
        code: code.into(),
    };
    let twice = [entry("a", "x"), entry("b", "x"), entry("a", "y")];
    assert_eq!(duplicates(&twice), ["x: a::X, b::X"]);
    assert_eq!(duplicates(&twice[1..]), Vec::<String>::new());
}
