#![cfg(test)]

use auth::totp::{
    DIGITS, MODULUS, SECRET_BYTES, STEP_SECS, base32_decode, base32_encode, format_code,
    generate_secret, hotp_value, otpauth_uri, step_at, totp, verify,
};

const SECRET: &[u8; 20] = b"12345678901234567890";

const RFC6238_SHA1: [(i64, u32); 6] = [
    (59, 94_287_082),
    (1_111_111_109, 7_081_804),
    (1_111_111_111, 14_050_471),
    (1_234_567_890, 89_005_924),
    (2_000_000_000, 69_279_037),
    (20_000_000_000, 65_353_130),
];

const RFC4226_SIX_DIGITS: [u32; 10] = [
    755_224, 287_082, 359_152, 969_429, 338_314, 254_676, 287_922, 162_583, 399_871, 520_489,
];

const RFC4226_TRUNCATED: [u32; 10] = [
    1_284_755_224,
    1_094_287_082,
    137_359_152,
    1_726_969_429,
    1_640_338_314,
    868_254_676,
    1_918_287_922,
    82_162_583,
    673_399_871,
    645_520_489,
];

fn code(step: i64) -> String {
    format_code(totp(SECRET, step))
}

#[test]
fn r3_policy_constants() {
    assert_eq!(
        (SECRET_BYTES, STEP_SECS, DIGITS, MODULUS),
        (20, 30, 6, 1_000_000)
    );
}

#[test]
fn r3_rfc6238_sha1_vectors_reduced_to_six_digits() {
    for (unix, eight_digits) in RFC6238_SHA1 {
        let step = step_at(unix);
        assert_eq!(
            hotp_value(SECRET, step) % 100_000_000,
            eight_digits,
            "{unix}"
        );
        assert_eq!(totp(SECRET, step), eight_digits % 1_000_000, "{unix}");
    }
    assert_eq!(code(step_at(59)), "287082");
    assert_eq!(code(step_at(1_111_111_109)), "081804");
    assert_eq!(code(step_at(1_234_567_890)), "005924");
}

#[test]
fn r3_rfc4226_six_digit_vectors() {
    for (counter, expected) in RFC4226_SIX_DIGITS.iter().enumerate() {
        let step = i64::try_from(counter).unwrap();
        assert_eq!(totp(SECRET, step), *expected, "{counter}");
        assert_eq!(
            hotp_value(SECRET, step),
            RFC4226_TRUNCATED[counter],
            "{counter}"
        );
    }
}

#[test]
fn r3_steps_are_thirty_seconds() {
    assert_eq!(step_at(0), 0);
    assert_eq!(step_at(29), 0);
    assert_eq!(step_at(30), 1);
    assert_eq!(step_at(59), 1);
    assert_eq!(step_at(1_111_111_109), 37_037_036);
    assert_eq!(step_at(20_000_000_000), 666_666_666);
}

#[test]
fn r3_codes_are_zero_padded_to_six_digits() {
    assert_eq!(format_code(5_924), "005924");
    assert_eq!(format_code(0), "000000");
    assert_eq!(format_code(999_999), "999999");
}

#[test]
fn r3_the_window_is_one_step_either_side() {
    let now = 50_000_000;
    for offset in [-1, 0, 1] {
        let step = now + offset;
        assert_eq!(
            verify(SECRET, &code(step), now, None),
            Some(step),
            "{offset}"
        );
    }
    for offset in [-3, -2, 2, 3] {
        assert_eq!(
            verify(SECRET, &code(now + offset), now, None),
            None,
            "{offset}"
        );
    }
}

#[test]
fn e2_replay_needs_a_step_greater_than_the_last_one() {
    let now = 50_000_000;
    let current = code(now);
    assert_eq!(verify(SECRET, &current, now, Some(now - 1)), Some(now));
    assert_eq!(verify(SECRET, &current, now, Some(now)), None);
    assert_eq!(verify(SECRET, &current, now, Some(now + 1)), None);
    assert_eq!(verify(SECRET, &code(now - 1), now, Some(now - 1)), None);
    assert_eq!(
        verify(SECRET, &code(now + 1), now, Some(now)),
        Some(now + 1)
    );
    assert_eq!(
        verify(SECRET, &code(now - 1), now, Some(now - 2)),
        Some(now - 1)
    );
}

#[test]
fn r3_only_exactly_six_ascii_digits_are_accepted() {
    let now = 50_000_000;
    let good = code(now);
    assert_eq!(verify(SECRET, &good, now, None), Some(now));
    for bad in [
        format!("{good}0"),
        good.get(..5).unwrap().to_string(),
        format!(" {}", good.get(1..).unwrap()),
        format!("{}a", good.get(..5).unwrap()),
        String::new(),
        "١٢٣٤٥٦".to_string(),
    ] {
        assert_eq!(verify(SECRET, &bad, now, None), None, "{bad:?}");
    }
    let other = if good == "000000" { "000001" } else { "000000" };
    assert_eq!(verify(SECRET, other, now, None), None);
}

#[test]
fn r3_another_secret_gives_other_codes() {
    let other = [7u8; 20];
    let now = 50_000_000;
    assert_ne!(totp(&other, now), totp(SECRET, now));
    assert_eq!(verify(&other, &code(now), now, None), None);
}

#[test]
fn r3_generated_secrets_are_random() {
    let first = generate_secret();
    let second = generate_secret();
    assert_ne!(first, second);
    assert_ne!(first, [0u8; 20]);
}

#[test]
fn r3_base32_known_values() {
    let cases: [(&[u8], &str); 7] = [
        (b"", ""),
        (b"f", "MY"),
        (b"fo", "MZXQ"),
        (b"foo", "MZXW6"),
        (b"foob", "MZXW6YQ"),
        (b"fooba", "MZXW6YTB"),
        (b"foobar", "MZXW6YTBOI"),
    ];
    for (bytes, text) in cases {
        assert_eq!(base32_encode(bytes), text);
        assert_eq!(base32_decode(text).as_deref(), Some(bytes), "{text}");
    }
    let secret = base32_encode(SECRET);
    assert_eq!(secret, "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
}

#[test]
fn r3_base32_round_trips_every_length() {
    for length in 0..=40usize {
        let bytes: Vec<u8> = (0..length)
            .map(|i| u8::try_from((i * 37 + 251) % 256).unwrap())
            .collect();
        let text = base32_encode(&bytes);
        assert_eq!(text.len(), (length * 8).div_ceil(5));
        assert_eq!(base32_decode(&text), Some(bytes), "{length}");
    }
    let all: Vec<u8> = (0..=255).collect();
    assert_eq!(base32_decode(&base32_encode(&all)), Some(all));
    let secret = generate_secret();
    assert_eq!(
        base32_decode(&base32_encode(&secret)).as_deref(),
        Some(&secret[..])
    );
}

#[test]
fn r3_base32_rejects_bad_input() {
    for bad in [
        "MZXW6=", "mzxw6", "MZXW1", "M", "MZX", "MZXW6Y", "MZ XW", "MZ", "MZXR",
    ] {
        assert_eq!(base32_decode(bad), None, "{bad}");
    }
    assert_eq!(base32_decode("MY"), Some(b"f".to_vec()));
    assert_eq!(base32_decode("MZXQ"), Some(b"fo".to_vec()));
}

#[test]
fn r3_the_setup_uri_is_percent_encoded() {
    let uri = otpauth_uri("Test App", "ann.fictional+mfa@example.com", SECRET);
    assert_eq!(
        uri,
        "otpauth://totp/Test%20App:ann.fictional%2Bmfa%40example.com\
         ?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Test%20App\
         &algorithm=SHA1&digits=6&period=30"
    );
    let uri = otpauth_uri("A-b_c.d~é/&:?", "x", SECRET);
    assert!(
        uri.starts_with("otpauth://totp/A-b_c.d~%C3%A9%2F%26%3A%3F:x?secret="),
        "{uri}"
    );
    assert!(uri.contains("&issuer=A-b_c.d~%C3%A9%2F%26%3A%3F&"), "{uri}");
}
