use std::fmt;

use kernel::AppError;
use kernel::Code;

pub const PREFIX: &str = "iso6523-actorid-upis::";
pub const NL_KVK: &str = "0106";
pub const NL_OIN: &str = "0190";
pub const NL_VAT: &str = "9944";
pub const BE_ENTERPRISE: &str = "0208";
pub const BE_VAT: &str = "9925";
pub const SCHEME_UNSUPPORTED: Code = Code::new("peppol_scheme_unsupported");
pub const IDENTIFIER_INVALID: Code = Code::new("peppol_identifier_invalid");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticipantError {
    SchemeUnsupported,
    IdentifierInvalid,
}

impl ParticipantError {
    pub fn code(self) -> Code {
        match self {
            ParticipantError::SchemeUnsupported => SCHEME_UNSUPPORTED,
            ParticipantError::IdentifierInvalid => IDENTIFIER_INVALID,
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            ParticipantError::SchemeUnsupported => {
                "Only the Peppol schemes 0106, 0190, 9944, 0208 and 9925 are supported"
            }
            ParticipantError::IdentifierInvalid => "The Peppol identifier does not fit its scheme",
        }
    }
}

impl From<ParticipantError> for AppError {
    fn from(error: ParticipantError) -> AppError {
        AppError::Conflict {
            code: error.code(),
            message: error.message().into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ParticipantId {
    scheme: String,
    value: String,
}

fn digits(value: &str, count: usize) -> bool {
    value.len() == count && value.bytes().all(|byte| byte.is_ascii_digit())
}

pub fn be_enterprise(value: &str) -> bool {
    match value.parse::<u64>() {
        Ok(number) if digits(value, 10) && value.starts_with(['0', '1']) => {
            97 - number / 100 % 97 == number % 100
        }
        _ => false,
    }
}

fn nl_vat(value: &str) -> bool {
    value.starts_with("NL")
        && value.get(2..11).is_some_and(|number| digits(number, 9))
        && value.get(11..12) == Some("B")
        && value.get(12..).is_some_and(|suffix| digits(suffix, 2))
}

fn be_vat(value: &str) -> bool {
    value.strip_prefix("BE").is_some_and(be_enterprise)
}

fn check(scheme: &str) -> Result<fn(&str) -> bool, ParticipantError> {
    match scheme {
        NL_KVK => Ok(|value| digits(value, 8)),
        NL_OIN => Ok(|value| digits(value, 20)),
        NL_VAT => Ok(nl_vat),
        BE_ENTERPRISE => Ok(be_enterprise),
        BE_VAT => Ok(be_vat),
        _ => Err(ParticipantError::SchemeUnsupported),
    }
}

pub fn qualified(scheme: &str, value: &str) -> String {
    format!("{PREFIX}{scheme}:{value}")
}

impl ParticipantId {
    pub fn new(scheme: &str, value: &str) -> Result<ParticipantId, ParticipantError> {
        let valid = check(scheme)?;
        let value = value.to_ascii_uppercase();
        if !valid(&value) {
            return Err(ParticipantError::IdentifierInvalid);
        }
        Ok(ParticipantId {
            scheme: scheme.to_string(),
            value,
        })
    }

    pub fn parse(text: &str) -> Result<ParticipantId, ParticipantError> {
        let bare = text.strip_prefix(PREFIX).unwrap_or(text);
        let (scheme, value) = bare
            .split_once(':')
            .ok_or(ParticipantError::IdentifierInvalid)?;
        ParticipantId::new(scheme, value)
    }

    pub fn scheme(&self) -> &str {
        &self.scheme
    }

    pub fn value(&self) -> &str {
        &self.value
    }
}

impl fmt::Display for ParticipantId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&qualified(&self.scheme, &self.value))
    }
}
