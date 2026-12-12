use std::str::FromStr;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{AppError, FieldError};

pub use crate::codes::INVALID_LOCALE;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    Nl,
    En,
}

impl Locale {
    pub const ALL: [Locale; 2] = [Locale::Nl, Locale::En];
    pub const DEFAULT: Locale = Locale::Nl;

    pub fn as_str(&self) -> &'static str {
        match self {
            Locale::Nl => "nl",
            Locale::En => "en",
        }
    }

    pub fn parse_field(value: &str, field: &str) -> Result<Locale, AppError> {
        match value {
            "nl" => Ok(Locale::Nl),
            "en" => Ok(Locale::En),
            _ => Err(AppError::Validation {
                fields: vec![FieldError {
                    field: field.into(),
                    code: INVALID_LOCALE,
                    detail: None,
                    message: "Language must be nl or en".into(),
                }],
            }),
        }
    }
}

impl FromStr for Locale {
    type Err = AppError;

    fn from_str(value: &str) -> Result<Locale, AppError> {
        Locale::parse_field(value, "locale")
    }
}

impl TryFrom<String> for Locale {
    type Error = AppError;

    fn try_from(value: String) -> Result<Locale, AppError> {
        value.parse()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invalid(field: &str) -> Result<Locale, AppError> {
        Err(AppError::Validation {
            fields: vec![FieldError {
                field: field.into(),
                code: INVALID_LOCALE,
                detail: None,
                message: "Language must be nl or en".into(),
            }],
        })
    }

    #[test]
    fn codes_parse_exactly() {
        assert_eq!(Locale::parse_field("nl", "f"), Ok(Locale::Nl));
        assert_eq!(Locale::parse_field("en", "f"), Ok(Locale::En));
        for bad in ["NL", "en-GB", "de", "", " nl", "En"] {
            assert_eq!(
                Locale::parse_field(bad, "document_locale"),
                invalid("document_locale")
            );
        }
        assert_eq!("en".parse::<Locale>(), Ok(Locale::En));
        assert_eq!("nl".parse::<Locale>(), Ok(Locale::Nl));
        assert_eq!("xx".parse::<Locale>(), invalid("locale"));
        assert_eq!(Locale::try_from("en".to_string()), Ok(Locale::En));
        assert_eq!(Locale::try_from("EN".to_string()), invalid("locale"));
    }

    #[test]
    fn constants_and_codes_are_fixed() {
        assert_eq!(Locale::ALL, [Locale::Nl, Locale::En]);
        assert_eq!(Locale::DEFAULT, Locale::Nl);
        assert_eq!(Locale::Nl.as_str(), "nl");
        assert_eq!(Locale::En.as_str(), "en");
        assert_eq!(INVALID_LOCALE, "invalid_locale");
    }

    #[test]
    fn serde_uses_the_lowercase_codes() {
        assert_eq!(serde_json::to_value(Locale::En).unwrap(), "en");
        assert_eq!(serde_json::to_value(Locale::Nl).unwrap(), "nl");
        let parsed: Locale = serde_json::from_str("\"en\"").unwrap();
        assert_eq!(parsed, Locale::En);
        assert!(serde_json::from_str::<Locale>("\"EN\"").is_err());
        assert_eq!(<Locale as ToSchema>::name(), "Locale");
    }
}
