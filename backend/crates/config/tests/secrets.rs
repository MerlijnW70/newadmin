#![cfg(test)]

use config::secrets::{DATA_KEY_BYTES, DATA_KEY_VAR};
use config::{ConfigError, DataKey, Settings};

const TEST_KEY: &str = "dGVzdC1rZXktdGVzdC1rZXktdGVzdC1rZXktdGVzdCE=";
const TEST_BYTES: &[u8; 32] = b"test-key-test-key-test-key-test!";

fn settings(value: Option<&str>) -> Result<Settings, ConfigError> {
    let value = value.map(str::to_string);
    Settings::from_lookup(&move |name: &str| (name == DATA_KEY_VAR).then(|| value.clone())?)
}

fn rejection(value: &str) -> String {
    let error = settings(Some(value)).unwrap_err();
    let ConfigError::InvalidVar { var, value, reason } = &error else {
        panic!("expected ConfigError::InvalidVar, got {error:?}");
    };
    assert_eq!(*var, "APP_DATA_KEY");
    assert_eq!(value, "***");
    let text = error.to_string();
    assert!(text.contains("APP_DATA_KEY"), "{text}");
    reason.clone()
}

#[test]
fn r1_a_valid_key_is_parsed_into_its_bytes() {
    assert_eq!(DATA_KEY_VAR, "APP_DATA_KEY");
    assert_eq!(DATA_KEY_BYTES, 32);
    let key = settings(Some(TEST_KEY)).unwrap().data_key.unwrap();
    assert_eq!(key.expose(), TEST_BYTES);
    assert_eq!(key, DataKey::new(*TEST_BYTES));
    let padded = format!("  {TEST_KEY}\n");
    assert_eq!(DataKey::parse(&padded).unwrap(), key);
}

#[test]
fn r1_bad_base64_is_a_config_error() {
    for value in [
        "not base64!",
        "dGVzdC1rZXkt*GVzdC1rZXktdGVzdC1rZXktdGVzdCE=",
        "abc",
    ] {
        assert_eq!(rejection(value), "must be base64", "{value}");
    }
}

#[test]
fn r1_a_wrong_length_is_a_config_error() {
    let short = "dGVzdC1rZXktdGVzdC1rZXktdGVzdC1rZXktdGVzdA==";
    let long = "dGVzdC1rZXktdGVzdC1rZXktdGVzdC1rZXktdGVzdCEh";
    for value in [short, long, "AAAA"] {
        assert_eq!(
            rejection(value),
            "must decode to exactly 32 bytes",
            "{value}"
        );
    }
}

#[test]
fn r1_an_unset_or_empty_key_is_none() {
    for value in [None, Some(""), Some("   ")] {
        assert_eq!(settings(value).unwrap().data_key, None, "{value:?}");
    }
    let all = Settings::from_lookup(&|_| None).unwrap();
    assert_eq!(all.data_key, None);
}

#[test]
fn r1_debug_output_is_redacted() {
    let key = DataKey::new(*TEST_BYTES);
    assert_eq!(format!("{key:?}"), "DataKey(***)");
    let debug = format!("{:?}", settings(Some(TEST_KEY)).unwrap());
    assert!(debug.contains("data_key: Some(DataKey(***))"), "{debug}");
    assert!(!debug.contains("test-key"), "{debug}");
    assert!(!debug.contains(TEST_KEY), "{debug}");
    let error = settings(Some("dGVzdA==")).unwrap_err().to_string();
    assert!(!error.contains("dGVzdA=="), "{error}");
}
