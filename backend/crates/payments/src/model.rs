use kernel::UserId;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::types::Uuid;
use utoipa::ToSchema;

pub const METHODS: [&str; 6] = [
    "bank_transfer",
    "cash",
    "card",
    "direct_debit",
    "payment_provider",
    "other",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Payment {
    pub id: Uuid,
    pub document_id: Uuid,
    pub amount: String,
    #[schema(format = Date)]
    pub paid_on: String,
    pub method: String,
    pub reference: Option<String>,
    pub note: Option<String>,
    pub created_by: UserId,
    #[schema(format = DateTime)]
    pub created_at: String,
    pub voided: bool,
    #[schema(format = DateTime)]
    pub voided_at: Option<String>,
    pub voided_by: Option<UserId>,
    pub void_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct PaymentSummary {
    pub due: String,
    pub paid: String,
    pub outstanding: String,
    pub status: String,
    pub overdue: bool,
    pub days_overdue: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct DocumentPayments {
    pub payments: Vec<Payment>,
    pub summary: PaymentSummary,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ReceivablesQuery {
    pub status: Option<String>,
    pub client_id: Option<Uuid>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Receivable {
    pub document_id: Uuid,
    pub number: String,
    pub client_id: Uuid,
    pub client_name: String,
    #[schema(format = Date)]
    pub issue_date: String,
    #[schema(format = Date)]
    pub due_date: Option<String>,
    pub due: String,
    pub paid: String,
    pub outstanding: String,
    pub status: String,
    pub overdue: bool,
    pub days_overdue: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ReceivablesPage {
    pub items: Vec<Receivable>,
    pub count: usize,
    pub total_outstanding: String,
    pub total_overdue: String,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct PaymentRow {
    pub(crate) id: Uuid,
    pub(crate) document_id: Uuid,
    pub(crate) amount: Decimal,
    pub(crate) paid_on: String,
    pub(crate) method: String,
    pub(crate) reference: Option<String>,
    pub(crate) note: Option<String>,
    pub(crate) created_by: Uuid,
    pub(crate) created_at: String,
    pub(crate) voided_at: Option<String>,
    pub(crate) voided_by: Option<Uuid>,
    pub(crate) void_reason: Option<String>,
}

pub(crate) const PAYMENT_COLUMNS: &str = "id, document_id, amount, \
     to_char(paid_on, 'YYYY-MM-DD') AS paid_on, method, reference, note, created_by, \
     to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS created_at, \
     to_char(voided_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS voided_at, \
     voided_by, void_reason";

pub(crate) fn plain(value: Decimal) -> String {
    let mut value = value;
    value.rescale(2);
    value.to_string()
}

impl PaymentRow {
    pub(crate) fn view(self) -> Payment {
        Payment {
            id: self.id,
            document_id: self.document_id,
            amount: plain(self.amount),
            paid_on: self.paid_on,
            method: self.method,
            reference: self.reference,
            note: self.note,
            created_by: UserId::from_uuid(self.created_by),
            created_at: self.created_at,
            voided: self.voided_at.is_some(),
            voided_at: self.voided_at,
            voided_by: self.voided_by.map(UserId::from_uuid),
            void_reason: self.void_reason,
        }
    }
}
