#![cfg(test)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use auth::breach::{HASH_CHARS, MAX_LINE_BYTES, parse_hash, sha1_hex};
use auth::{BreachList, BreachListError, PasswordContext, PasswordPolicy};
use uuid::Uuid;

const PRESENT: [&str; 5] = [
    "pumpkin lantern 42",
    "violet harbor sails",
    "copper meadow tune",
    "quiet orbit waffle",
    "marble cactus drift",
];
const ABSENT: &str = "never listed phrase";

struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        let dir = std::env::temp_dir().join(format!("breach-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            eprintln!("cannot remove {}: {error}", self.0.display());
        }
    }
}

fn hex(password: &str) -> String {
    String::from_utf8(sha1_hex(password).to_vec()).unwrap()
}

fn sorted(passwords: &[&str]) -> Vec<String> {
    let mut hashes: Vec<String> = passwords.iter().map(|p| hex(p)).collect();
    hashes.sort();
    hashes
}

fn file(lines: &[String], ending: &str) -> Vec<u8> {
    lines
        .iter()
        .map(|line| format!("{line}{ending}"))
        .collect::<String>()
        .into_bytes()
}

fn counted(hashes: &[String]) -> Vec<String> {
    hashes
        .iter()
        .enumerate()
        .map(|(at, hash)| format!("{hash}:{}", at * 7 + 1))
        .collect()
}

fn opened(path: &Path) -> BreachList {
    BreachList::open(path).unwrap()
}

fn open_error(dir: &Dir, bytes: &[u8]) -> BreachListError {
    BreachList::open(&dir.write("list.txt", bytes)).unwrap_err()
}

fn first_of(hashes: &[String], password: &str) -> bool {
    hashes[0] == hex(password)
}

#[test]
fn sha1_is_uppercase_hex_of_the_password() {
    assert_eq!(hex("password"), "5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8");
    assert_eq!(hex(""), "DA39A3EE5E6B4B0D3255BFEF95601890AFD80709");
    assert_eq!(HASH_CHARS, 40);
    assert_eq!(MAX_LINE_BYTES, 4096);
}

#[test]
fn lines_parse_with_or_without_a_count_and_any_ending() {
    let upper = *b"5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8";
    for line in [
        "5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8",
        "5baa61e4c9b93f3f0682250b6cf8331b7ee68fd8:12",
        "5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8:3\n",
        "5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8:3\r\n",
        "5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8\r\n",
    ] {
        assert_eq!(parse_hash(line.as_bytes()), Some(upper), "{line:?}");
    }
    for line in [
        "",
        "5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD",
        "5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD80",
        "5BAA61E4C9B93F3F0682250B6CF8331B7EE68FDG",
        "5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8:",
        "5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8:1x",
        "5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8 :1",
        "5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8\r\r\n",
    ] {
        assert_eq!(parse_hash(line.as_bytes()), None, "{line:?}");
    }
}

#[test]
fn first_last_and_middle_entries_are_found_in_both_line_endings() {
    let dir = Dir::new();
    let hashes = sorted(&PRESENT);
    for (name, ending) in [("lf.txt", "\n"), ("crlf.txt", "\r\n")] {
        for lines in [hashes.clone(), counted(&hashes)] {
            let list = opened(&dir.write(name, &file(&lines, ending)));
            for password in PRESENT {
                assert_eq!(list.contains(password), Ok(true), "{name} {password}");
            }
            assert_eq!(list.contains(ABSENT), Ok(false), "{name}");
        }
    }
    assert!(PRESENT.iter().any(|p| first_of(&hashes, p)));
}

#[test]
fn a_file_without_a_final_newline_still_finds_its_last_entry() {
    let dir = Dir::new();
    let hashes = sorted(&PRESENT);
    let mut bytes = file(&counted(&hashes), "\r\n");
    bytes.truncate(bytes.len() - 2);
    let list = opened(&dir.write("tail.txt", &bytes));
    assert_eq!(list.size(), bytes.len() as u64);
    for password in PRESENT {
        assert_eq!(list.contains(password), Ok(true), "{password}");
    }
}

#[test]
fn absent_hashes_before_after_and_between_entries_are_not_found() {
    let dir = Dir::new();
    let low = "0".repeat(39) + "1";
    let middle_a = "8".repeat(40);
    let middle_b = "8".repeat(39) + "A";
    let high = "F".repeat(39) + "E";
    let lines = vec![
        low.clone(),
        middle_a.clone(),
        middle_b.clone(),
        high.clone(),
    ];
    let list = opened(&dir.write("edges.txt", &file(&lines, "\n")));
    let before = (0..10_000)
        .map(|n| format!("absent-before-{n}"))
        .find(|p| hex(p) < low);
    let after = (0..10_000)
        .map(|n| format!("absent-after-{n}"))
        .find(|p| hex(p) > high);
    let between = (0..100_000)
        .map(|n| format!("absent-between-{n}"))
        .find(|p| hex(p) > middle_a && hex(p) < middle_b);
    let found = (0..100_000)
        .map(|n| format!("absent-gap-{n}"))
        .find(|p| hex(p) > middle_b && hex(p) < high)
        .unwrap();
    assert_eq!(list.contains(&found), Ok(false));
    for probe in [before, after, between].into_iter().flatten() {
        assert_eq!(list.contains(&probe), Ok(false), "{probe}");
    }
    let lines = vec![hex(ABSENT)];
    let single = opened(&dir.write("single.txt", &file(&lines, "\n")));
    assert_eq!(single.contains(ABSENT), Ok(true));
    assert_eq!(single.contains(PRESENT[0]), Ok(false));
}

#[test]
fn entries_outside_the_listed_range_are_not_found() {
    let dir = Dir::new();
    let hashes = sorted(&PRESENT);
    let inner = hashes[1..4].to_vec();
    let list = opened(&dir.write("inner.txt", &file(&inner, "\n")));
    let outside: Vec<&str> = PRESENT
        .iter()
        .copied()
        .filter(|p| !inner.contains(&hex(p)))
        .collect();
    assert_eq!(outside.len(), 2);
    for password in outside {
        assert_eq!(list.contains(password), Ok(false), "{password}");
    }
    for hash in &inner {
        let password = PRESENT.iter().find(|p| &hex(p) == hash).unwrap();
        assert_eq!(list.contains(password), Ok(true));
    }
}

#[test]
fn lowercase_hex_lines_are_matched() {
    let dir = Dir::new();
    let lower: Vec<String> = counted(&sorted(&PRESENT))
        .iter()
        .map(|line| line.to_lowercase())
        .collect();
    let list = opened(&dir.write("lower.txt", &file(&lower, "\n")));
    for password in PRESENT {
        assert_eq!(list.contains(password), Ok(true), "{password}");
    }
    assert_eq!(list.contains(ABSENT), Ok(false));
}

#[test]
fn a_ten_thousand_entry_file_finds_every_entry_and_rejects_others() {
    let dir = Dir::new();
    let passwords: Vec<String> = (0..10_000).map(|n| format!("generated-{n}")).collect();
    let refs: Vec<&str> = passwords.iter().map(String::as_str).collect();
    let hashes = sorted(&refs);
    assert_eq!(hashes.len(), 10_000);
    let list = opened(&dir.write("big.txt", &file(&counted(&hashes), "\r\n")));
    for password in &passwords {
        assert_eq!(list.contains(password), Ok(true), "{password}");
    }
    for n in 0..2_000 {
        let other = format!("other-{n}");
        assert_eq!(list.contains(&other), Ok(false), "{other}");
    }
}

#[test]
fn every_open_error_is_reported() {
    let dir = Dir::new();
    let missing = dir.0.join("missing.txt");
    let Err(BreachListError::Unreadable(detail)) = BreachList::open(&missing) else {
        panic!("a missing file must be unreadable");
    };
    assert!(!detail.is_empty());
    assert_eq!(open_error(&dir, b""), BreachListError::Empty);
    let a = "A".repeat(40);
    let b = "B".repeat(40);
    let cases: [(String, BreachListError); 8] = [
        ("\n".into(), BreachListError::InvalidFirstLine),
        (format!("xyz\n{b}\n"), BreachListError::InvalidFirstLine),
        (format!("{a}:\n{b}\n"), BreachListError::InvalidFirstLine),
        (format!("{a}\n{b}:x\n"), BreachListError::InvalidLastLine),
        (format!("{a}\n{b}\n\n"), BreachListError::InvalidLastLine),
        (
            format!("{a}\n{}\n", "C".repeat(41)),
            BreachListError::InvalidLastLine,
        ),
        (format!("{b}\n{a}\n"), BreachListError::OutOfOrder),
        (format!("{b}:1\r\n{a}:2\r\n"), BreachListError::OutOfOrder),
    ];
    for (text, expected) in cases {
        assert_eq!(open_error(&dir, text.as_bytes()), expected, "{text:?}");
    }
    let long = format!("{a}\n{}\n", "1".repeat(5000));
    assert_eq!(
        open_error(&dir, long.as_bytes()),
        BreachListError::InvalidLastLine
    );
    let wide_first = format!("{a}:{}\n{b}\n", "1".repeat(5000));
    assert_eq!(
        open_error(&dir, wide_first.as_bytes()),
        BreachListError::InvalidFirstLine
    );
    let fitting = format!("{a}:{}\n{b}:{}\n", "1".repeat(4000), "2".repeat(4000));
    assert!(BreachList::open(&dir.write("fit.txt", fitting.as_bytes())).is_ok());
    assert!(BreachList::open(&dir.write("one.txt", a.as_bytes())).is_ok());
    let equal = format!("{a}\n{a}\n");
    assert!(BreachList::open(&dir.write("equal.txt", equal.as_bytes())).is_ok());
}

#[test]
fn open_errors_describe_the_problem() {
    let texts = [
        (BreachListError::Empty, "the file is empty"),
        (
            BreachListError::InvalidFirstLine,
            "the first line is not 40 hex characters optionally followed by :count",
        ),
        (
            BreachListError::InvalidLastLine,
            "the last line is not 40 hex characters optionally followed by :count",
        ),
        (
            BreachListError::OutOfOrder,
            "the first hash is greater than the last; the file is not sorted",
        ),
        (
            BreachListError::Unreadable("denied".into()),
            "cannot read the file: denied",
        ),
    ];
    for (error, text) in texts {
        assert_eq!(error.to_string(), text);
    }
}

#[test]
fn a_malformed_middle_line_is_an_internal_error() {
    let dir = Dir::new();
    let hashes = sorted(&PRESENT);
    let lines = vec![hashes[0].clone(), "garbage".into(), hashes[4].clone()];
    let list = opened(&dir.write("broken.txt", &file(&lines, "\n")));
    assert_eq!(
        list.contains(PRESENT[0]).unwrap_err(),
        kernel::AppError::Internal("the breached password list has a malformed line".into())
    );
}

#[test]
fn a_removed_file_is_an_internal_error_on_lookup() {
    let dir = Dir::new();
    let path = dir.write("gone.txt", &file(&sorted(&PRESENT), "\n"));
    let list = opened(&path);
    assert_eq!(list.path(), path.as_path());
    std::fs::remove_file(&path).unwrap();
    let Err(kernel::AppError::Internal(message)) = list.contains(PRESENT[0]) else {
        panic!("a removed file must fail the lookup");
    };
    assert!(
        message.starts_with("cannot read the breached password list: "),
        "{message}"
    );
}

#[tokio::test]
async fn e4_screening_reads_only_the_local_file_and_works_offline() {
    let dir = Dir::new();
    let listed = "harbor violet sails";
    let lines = counted(&sorted(&[listed, "quiet orbit waffle"]));
    let list = Arc::new(opened(&dir.write("offline.txt", &file(&lines, "\r\n"))));
    assert_eq!(list.contains(listed), Ok(true));
    let policy = PasswordPolicy::new("Ledger Lane", Some(list));
    let context = PasswordContext::default();
    let error = policy.screen(listed, &context).await.unwrap().unwrap();
    assert_eq!(
        (error.field.as_str(), error.code.as_str()),
        ("password", "password_breached")
    );
    assert_eq!(policy.is_breached(listed).await, Ok(true));
    assert_eq!(policy.screen(ABSENT, &context).await, Ok(None));
    assert_eq!(policy.is_breached(ABSENT).await, Ok(false));
    let manifest = include_str!("../Cargo.toml");
    for banned in ["reqwest", "hyper", "ureq", "http"] {
        assert!(!manifest.contains(banned), "{banned}");
    }
}

#[tokio::test]
async fn concurrent_lookups_each_use_their_own_handle() {
    let dir = Dir::new();
    let passwords: Vec<String> = (0..500).map(|n| format!("parallel-{n}")).collect();
    let refs: Vec<&str> = passwords.iter().map(String::as_str).collect();
    let list = Arc::new(opened(&dir.write("par.txt", &file(&sorted(&refs), "\n"))));
    let policy = Arc::new(PasswordPolicy::new("", Some(list)));
    let tasks: Vec<_> = passwords
        .iter()
        .map(|password| {
            let policy = Arc::clone(&policy);
            let password = password.clone();
            tokio::spawn(async move { policy.is_breached(&password).await })
        })
        .collect();
    for task in tasks {
        assert_eq!(task.await.unwrap(), Ok(true));
    }
}
