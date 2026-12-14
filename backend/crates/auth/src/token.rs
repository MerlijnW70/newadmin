use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore;
use rand::rngs::OsRng;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

pub const TOKEN_BYTES: usize = 32;

#[derive(Clone, PartialEq, Eq)]
pub struct Token([u8; TOKEN_BYTES]);

impl Token {
    pub fn generate() -> Token {
        let mut bytes = [0u8; TOKEN_BYTES];
        OsRng.fill_bytes(&mut bytes);
        Token(bytes)
    }

    pub fn encode(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.0)
    }

    pub fn decode(text: &str) -> Option<Token> {
        let bytes = URL_SAFE_NO_PAD.decode(text).ok()?;
        bytes.try_into().ok().map(Token)
    }

    pub fn hash(&self) -> [u8; 32] {
        Sha256::digest(self.0).into()
    }

    pub fn as_bytes(&self) -> &[u8; TOKEN_BYTES] {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(***)")
    }
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.ct_eq(b).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_tokens_are_random_and_encode_to_43_url_safe_chars() {
        let first = Token::generate();
        let second = Token::generate();
        assert_ne!(first, second);
        assert_ne!(first.as_bytes(), &[0u8; 32]);
        let text = first.encode();
        assert_eq!(text.len(), 43);
        assert!(
            text.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        );
        assert_eq!(Token::decode(&text), Some(first));
    }

    #[test]
    fn known_bytes_encode_hash_and_decode() {
        let token = Token([0xfb; 32]);
        let text = token.encode();
        assert_eq!(text, format!("{}-_s", "-_v7".repeat(10)));
        assert_eq!(Token::decode(&text), Some(token.clone()));
        assert_eq!(token.hash(), <[u8; 32]>::from(Sha256::digest([0xfb; 32])));
        assert_eq!(token.as_bytes(), &[0xfb; 32]);
    }

    #[test]
    fn decode_rejects_bad_lengths_and_alphabets() {
        let text = Token::generate().encode();
        assert_eq!(Token::decode(""), None);
        assert_eq!(Token::decode(text.get(..42).unwrap()), None);
        assert_eq!(Token::decode(&format!("{text}A")), None);
        assert_eq!(Token::decode(&format!("+{}", text.get(1..).unwrap())), None);
        assert_eq!(Token::decode(&format!("/{}", text.get(1..).unwrap())), None);
        assert_eq!(
            Token::decode(&format!("{}=", text.get(..42).unwrap())),
            None
        );
        assert_eq!(Token::decode(&"A".repeat(44)), None);
    }

    #[test]
    fn debug_is_redacted() {
        let token = Token::generate();
        let debug = format!("{token:?}");
        assert_eq!(debug, "Token(***)");
        assert!(!debug.contains(&token.encode()));
    }

    #[test]
    fn constant_time_eq_compares_content_and_length() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(constant_time_eq(b"", b""));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }
}
