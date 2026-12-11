use hmac::{KeyInit, Mac};
use rand::RngCore;
use rand::rngs::OsRng;
use sha1::Sha1;
use subtle::ConstantTimeEq;

pub const SECRET_BYTES: usize = 20;
pub const STEP_SECS: i64 = 30;
pub const DIGITS: usize = 6;
pub const MODULUS: u32 = 1_000_000;

const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

type HmacSha1 = hmac::Hmac<Sha1>;

const BLOCK_BYTES: usize = 64;

pub fn hotp_value(secret: &[u8; SECRET_BYTES], step: i64) -> u32 {
    let mut block = [0u8; BLOCK_BYTES];
    block[..SECRET_BYTES].copy_from_slice(secret);
    let mut mac = HmacSha1::new(&block.into());
    mac.update(&step.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let offset = usize::from(digest[19] & 0x0f);
    let word = [
        digest[offset],
        digest[offset + 1],
        digest[offset + 2],
        digest[offset + 3],
    ];
    u32::from_be_bytes(word) & 0x7fff_ffff
}

pub fn totp(secret: &[u8; SECRET_BYTES], step: i64) -> u32 {
    hotp_value(secret, step) % MODULUS
}

pub fn step_at(unix_secs: i64) -> i64 {
    unix_secs / STEP_SECS
}

pub fn format_code(code: u32) -> String {
    format!("{code:06}")
}

fn parse_code(text: &str) -> Option<[u8; DIGITS]> {
    let bytes: [u8; DIGITS] = text.as_bytes().try_into().ok()?;
    bytes.iter().all(u8::is_ascii_digit).then_some(bytes)
}

pub fn verify(
    secret: &[u8; SECRET_BYTES],
    code_text: &str,
    now: i64,
    last_step: Option<i64>,
) -> Option<i64> {
    let given = parse_code(code_text)?;
    for step in [now - 1, now, now + 1] {
        let expected = format_code(totp(secret, step));
        let equal: bool = expected.as_bytes().ct_eq(&given).into();
        if equal && last_step.is_none_or(|last| step > last) {
            return Some(step);
        }
    }
    None
}

pub fn generate_secret() -> [u8; SECRET_BYTES] {
    let mut secret = [0u8; SECRET_BYTES];
    OsRng.fill_bytes(&mut secret);
    secret
}

pub fn base32_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    for &byte in bytes {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(ALPHABET[((buffer >> bits) & 31) as usize]));
        }
    }
    if bits > 0 {
        out.push(char::from(ALPHABET[((buffer << (5 - bits)) & 31) as usize]));
    }
    out
}

pub fn base32_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    for byte in text.bytes() {
        let value = ALPHABET.iter().position(|&letter| letter == byte)?;
        buffer = (buffer << 5) | value as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    let leftover = buffer & ((1 << bits) - 1);
    (bits < 5 && leftover == 0).then_some(out)
}

fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub fn otpauth_uri(issuer: &str, account: &str, secret: &[u8; SECRET_BYTES]) -> String {
    let issuer = percent_encode(issuer);
    format!(
        "otpauth://totp/{issuer}:{}?secret={}&issuer={issuer}&algorithm=SHA1&digits=6&period=30",
        percent_encode(account),
        base32_encode(secret),
    )
}
