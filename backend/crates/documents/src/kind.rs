use kernel::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

macro_rules! stored_text {
    ($name:ident, $noun:literal, [$($variant:ident => $text:literal),+ $(,)?]) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $text),+
                }
            }

            pub fn parse(value: &str) -> Option<$name> {
                $name::ALL.iter().copied().find(|known| known.as_str() == value)
            }

            pub fn stored(value: &str) -> AppResult<$name> {
                $name::parse(value)
                    .ok_or_else(|| AppError::Internal(format!("unknown {} {value:?}", $noun)))
            }
        }

        impl TryFrom<String> for $name {
            type Error = AppError;

            fn try_from(value: String) -> AppResult<$name> {
                $name::stored(&value)
            }
        }
    };
}

stored_text!(DocumentKind, "document kind", [
    Quote => "quote",
    Invoice => "invoice",
    CreditNote => "credit_note",
]);

stored_text!(DocumentStatus, "document status", [
    Draft => "draft",
    Sent => "sent",
    Accepted => "accepted",
    Declined => "declined",
    Issued => "issued",
    Imported => "imported",
]);

stored_text!(DocumentRelation, "document relation", [
    ConvertedFrom => "converted_from",
    Credits => "credits",
]);

const QUOTE_STATUSES: [DocumentStatus; 5] = [
    DocumentStatus::Draft,
    DocumentStatus::Sent,
    DocumentStatus::Accepted,
    DocumentStatus::Declined,
    DocumentStatus::Imported,
];

const INVOICE_STATUSES: [DocumentStatus; 3] = [
    DocumentStatus::Draft,
    DocumentStatus::Issued,
    DocumentStatus::Imported,
];

impl DocumentKind {
    pub fn statuses(self) -> &'static [DocumentStatus] {
        match self {
            DocumentKind::Quote => &QUOTE_STATUSES,
            DocumentKind::Invoice | DocumentKind::CreditNote => &INVOICE_STATUSES,
        }
    }
}

#[cfg(test)]
#[path = "kind_tests.rs"]
mod tests;
