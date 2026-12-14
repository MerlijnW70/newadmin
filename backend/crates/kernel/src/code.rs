use std::fmt;

use serde::{Serialize, Serializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Code(&'static str);

const fn valid(code: &str) -> bool {
    let mut rest = code.as_bytes();
    let mut first = true;
    while let [byte, tail @ ..] = rest {
        let allowed =
            byte.is_ascii_lowercase() || (!first && (byte.is_ascii_digit() || *byte == b'_'));
        if !allowed {
            return false;
        }
        first = false;
        rest = tail;
    }
    !first
}

impl Code {
    pub const fn new(code: &'static str) -> Code {
        assert!(valid(code), "a code is lowercase snake_case");
        Code(code)
    }

    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for Code {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0)
    }
}

impl Serialize for Code {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}

impl PartialEq<&str> for Code {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: Code = Code::new("inbox_check_iban2");

    #[test]
    fn accepts_lowercase_snake_case_only() {
        for good in ["a", "not_found", "inbox_check_iban2", "a_", "a1_b"] {
            assert!(valid(good), "{good}");
        }
        for bad in [
            "",
            "_a",
            "1a",
            "Not_found",
            "not-found",
            "not found",
            "a.b",
            "aB",
            "é",
        ] {
            assert!(!valid(bad), "{bad}");
        }
    }

    #[test]
    #[should_panic(expected = "a code is lowercase snake_case")]
    fn a_bad_code_built_at_runtime_panics() {
        let text = String::from("Bad-Code");
        let leaked: &'static str = text.leak();
        let _ = Code::new(leaked);
    }

    #[test]
    fn shows_and_serializes_as_a_plain_string() {
        assert_eq!(SAMPLE.as_str(), "inbox_check_iban2");
        assert_eq!(SAMPLE.to_string(), "inbox_check_iban2");
        assert_eq!(format!("[{SAMPLE}]"), "[inbox_check_iban2]");
        assert_eq!(
            serde_json::to_string(&SAMPLE).unwrap(),
            "\"inbox_check_iban2\""
        );
        assert_eq!(
            serde_json::to_string(&vec![SAMPLE]).unwrap(),
            "[\"inbox_check_iban2\"]"
        );
    }

    #[test]
    fn compares_by_value_and_with_str() {
        assert_eq!(SAMPLE, Code::new("inbox_check_iban2"));
        assert_ne!(SAMPLE, Code::new("inbox_check_iban"));
        assert!(SAMPLE == "inbox_check_iban2");
        assert!(SAMPLE != "inbox_check_iban");
        assert!(SAMPLE != "inbox_check_iban22");
    }
}
