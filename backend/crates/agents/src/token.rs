use std::fmt;

use auth::Token;

pub const TOKEN_PREFIX: &str = "agt_";
pub const ENCODED_LEN: usize = 47;

#[derive(Clone, PartialEq, Eq)]
pub struct AgentToken(Token);

impl AgentToken {
    pub fn generate() -> AgentToken {
        AgentToken(Token::generate())
    }

    pub fn encode(&self) -> String {
        format!("{TOKEN_PREFIX}{}", self.0.encode())
    }

    pub fn parse(text: &str) -> Option<AgentToken> {
        text.strip_prefix(TOKEN_PREFIX)
            .and_then(Token::decode)
            .map(AgentToken)
    }

    pub fn hash(&self) -> [u8; 32] {
        self.0.hash()
    }
}

impl fmt::Debug for AgentToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AgentToken(***)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_tokens_encode_with_the_prefix_and_parse_back() {
        let first = AgentToken::generate();
        let second = AgentToken::generate();
        assert_ne!(first, second);
        let text = first.encode();
        assert_eq!(text.len(), ENCODED_LEN);
        assert!(text.starts_with("agt_"));
        assert!(
            text.get(4..)
                .unwrap()
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        );
        assert_eq!(AgentToken::parse(&text), Some(first.clone()));
        assert_eq!(first.hash(), first.0.hash());
        assert_ne!(first.hash(), second.hash());
    }

    #[test]
    fn known_bytes_encode_and_hash() {
        let inner = Token::decode(&format!("{}-_s", "-_v7".repeat(10))).unwrap();
        let token = AgentToken(inner.clone());
        assert_eq!(token.encode(), format!("agt_{}-_s", "-_v7".repeat(10)));
        assert_eq!(token.hash(), inner.hash());
    }

    #[test]
    fn parse_requires_the_exact_prefix_and_length() {
        let token = AgentToken::generate();
        let text = token.encode();
        let body = text.get(4..).unwrap();
        assert_eq!(AgentToken::parse(body), None);
        assert_eq!(AgentToken::parse(&format!("AGT_{body}")), None);
        assert_eq!(AgentToken::parse(&format!("agt{body}")), None);
        assert_eq!(AgentToken::parse(&format!(" {text}")), None);
        assert_eq!(AgentToken::parse(&format!("{text} ")), None);
        assert_eq!(AgentToken::parse(&format!("{text}A")), None);
        assert_eq!(AgentToken::parse(text.get(..46).unwrap()), None);
        assert_eq!(AgentToken::parse("agt_"), None);
        assert_eq!(AgentToken::parse(""), None);
        assert_eq!(AgentToken::parse(&format!("agt_{}", "A".repeat(44))), None);
    }

    #[test]
    fn debug_never_shows_the_secret() {
        let token = AgentToken::generate();
        let debug = format!("{token:?}");
        assert_eq!(debug, "AgentToken(***)");
        assert!(!debug.contains(token.encode().get(4..).unwrap()));
    }
}
