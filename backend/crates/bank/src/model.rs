use kernel::Code;
use kernel::money::{Currency, Money};
use kernel::{AppError, FieldError, UserId};
use serde::{Deserialize, Serialize};
use sqlx::types::Uuid;
use utoipa::ToSchema;

pub const INVALID_CAMT: Code = Code::new("invalid_camt");
pub const FILE_TOO_LARGE: Code = Code::new("file_too_large");
pub use kernel::codes::UNSUPPORTED_CURRENCY;
pub use kernel::codes::XML_TOO_DEEP;
pub const BALANCE_MISMATCH: Code = Code::new("balance_mismatch");
pub const INCONSISTENT_ENTRY: Code = Code::new("inconsistent_entry");
pub const STATEMENT_ALREADY_IMPORTED: Code = Code::new("statement_already_imported");
pub const TRANSACTION_NOT_OPEN: Code = Code::new("transaction_not_open");
pub const ALLOCATION_MISMATCH: Code = Code::new("allocation_mismatch");
pub const OUTSTANDING_CHANGED: Code = Code::new("outstanding_changed");
pub use kernel::codes::INVALID_STATUS;
pub const UNMATCHED: &str = "unmatched";
pub const MATCHED: &str = "matched";
pub const IGNORED: &str = "ignored";
pub const STATUSES: [&str; 3] = [UNMATCHED, MATCHED, IGNORED];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CamtError {
    Invalid(String),
    FileTooLarge,
    UnsupportedCurrency(String),
    BalanceMismatch(String),
    InconsistentEntry(String),
    XmlTooDeep,
}

impl CamtError {
    pub fn code(&self) -> Code {
        match self {
            CamtError::Invalid(_) => INVALID_CAMT,
            CamtError::FileTooLarge => FILE_TOO_LARGE,
            CamtError::UnsupportedCurrency(_) => UNSUPPORTED_CURRENCY,
            CamtError::BalanceMismatch(_) => BALANCE_MISMATCH,
            CamtError::InconsistentEntry(_) => INCONSISTENT_ENTRY,
            CamtError::XmlTooDeep => XML_TOO_DEEP,
        }
    }

    pub fn message(&self) -> String {
        match self {
            CamtError::Invalid(element) => format!("Invalid or missing CAMT.053 element {element}"),
            CamtError::FileTooLarge => "The file exceeds 10 MiB or 20000 entries".into(),
            CamtError::UnsupportedCurrency(currency) => {
                format!("Only EUR amounts are supported, found {currency}")
            }
            CamtError::BalanceMismatch(statement) => {
                format!(
                    "Statement {statement}: opening balance plus entries is not the closing balance"
                )
            }
            CamtError::InconsistentEntry(entry) => {
                format!("Entry {entry}: the transaction details do not add up to the entry amount")
            }
            CamtError::XmlTooDeep => {
                "The file is nested deeper than 64 levels or holds more than 1000000 elements"
                    .into()
            }
        }
    }
}

impl From<CamtError> for AppError {
    fn from(error: CamtError) -> Self {
        AppError::BadRequest {
            code: error.code(),
            message: error.message(),
        }
    }
}

pub fn invalid(element: &str) -> CamtError {
    CamtError::Invalid(element.into())
}

pub fn statement_already_imported() -> AppError {
    AppError::Conflict {
        code: STATEMENT_ALREADY_IMPORTED,
        message: "This bank statement has already been imported".into(),
    }
}

pub fn transaction_not_open() -> AppError {
    AppError::Conflict {
        code: TRANSACTION_NOT_OPEN,
        message: "The bank transaction is not in a state that allows this".into(),
    }
}

pub fn outstanding_changed() -> AppError {
    AppError::Conflict {
        code: OUTSTANDING_CHANGED,
        message: "The outstanding amount changed in the meantime; match this transaction by hand"
            .into(),
    }
}

pub fn allocation_mismatch() -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: "allocations".into(),
            code: ALLOCATION_MISMATCH,
            detail: None,
            message: "Give 1 to 20 allocations with the sign of the transaction that add up to \
                      its amount"
                .into(),
        }],
    }
}

pub fn plain(cents: i64) -> String {
    Money::from_cents(cents, Currency::Eur).to_plain_string()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedTransaction {
    pub booking_date: String,
    pub value_date: Option<String>,
    pub amount: i64,
    pub counterparty_name: Option<String>,
    pub counterparty_iban: Option<String>,
    pub remittance: Option<String>,
    pub structured_ref: Option<String>,
    pub end_to_end_id: Option<String>,
    pub bank_ref: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedStatement {
    pub statement_ref: String,
    pub account_iban: String,
    pub from_date: Option<String>,
    pub to_date: Option<String>,
    pub opening_balance: Option<i64>,
    pub closing_balance: Option<i64>,
    pub transactions: Vec<ParsedTransaction>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TxFacts<'a> {
    pub amount: i64,
    pub remittance: Option<&'a str>,
    pub structured_ref: Option<&'a str>,
    pub counterparty_name: Option<&'a str>,
}

impl ParsedTransaction {
    pub fn facts(&self) -> TxFacts<'_> {
        TxFacts {
            amount: self.amount,
            remittance: self.remittance.as_deref(),
            structured_ref: self.structured_ref.as_deref(),
            counterparty_name: self.counterparty_name.as_deref(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenItem {
    pub document_id: Uuid,
    pub number: String,
    pub client_name: String,
    pub outstanding: i64,
    pub credit_numbers: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MatchRule {
    Exact,
    Reference,
    AmountAndName,
    AmountOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Suggestion {
    pub document_id: Uuid,
    pub number: String,
    pub client_name: String,
    pub outstanding: String,
    pub rule: MatchRule,
    pub credit_note_number: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct StatementSummary {
    pub id: Uuid,
    pub account_iban: String,
    pub statement_ref: String,
    #[schema(format = Date)]
    pub from_date: Option<String>,
    #[schema(format = Date)]
    pub to_date: Option<String>,
    pub opening_balance: Option<String>,
    pub closing_balance: Option<String>,
    pub transactions: usize,
    pub exact_matches: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ImportedStatements {
    pub statements: Vec<StatementSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct StatementCounts {
    pub unmatched: i64,
    pub matched: i64,
    pub ignored: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct BankStatement {
    pub id: Uuid,
    pub account_iban: String,
    pub statement_ref: String,
    #[schema(format = Date)]
    pub from_date: Option<String>,
    #[schema(format = Date)]
    pub to_date: Option<String>,
    pub opening_balance: Option<String>,
    pub closing_balance: Option<String>,
    pub file_sha256: String,
    pub imported_by: UserId,
    #[schema(format = DateTime)]
    pub created_at: String,
    pub counts: StatementCounts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct BankTransaction {
    pub id: Uuid,
    pub statement_id: Uuid,
    pub position: i32,
    #[schema(format = Date)]
    pub booking_date: String,
    #[schema(format = Date)]
    pub value_date: Option<String>,
    pub amount: String,
    pub counterparty_name: Option<String>,
    pub counterparty_iban: Option<String>,
    pub remittance: Option<String>,
    pub structured_ref: Option<String>,
    pub end_to_end_id: Option<String>,
    pub bank_ref: Option<String>,
    pub status: String,
    pub ignore_reason: Option<String>,
    pub decided_by: Option<UserId>,
    #[schema(format = DateTime)]
    pub decided_at: Option<String>,
    pub payment_ids: Vec<Uuid>,
    pub suggestions: Vec<Suggestion>,
    pub auto_matchable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TransactionsQuery {
    pub status: Option<String>,
    pub statement_id: Option<Uuid>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct TransactionsPage {
    pub items: Vec<BankTransaction>,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Allocation {
    pub document_id: Uuid,
    pub amount: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MatchTransaction {
    pub transaction_id: Uuid,
    pub allocations: Vec<Allocation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UnmatchTransaction {
    pub transaction_id: Uuid,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SkippedTransaction {
    pub transaction_id: Uuid,
    pub code: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct AutoMatchResult {
    pub matched: Vec<Uuid>,
    pub skipped: Vec<SkippedTransaction>,
}
