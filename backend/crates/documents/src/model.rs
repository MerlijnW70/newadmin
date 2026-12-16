use kernel::Locale;
use kernel::date::Date;
use kernel::money::{Quantity, UnitPrice, VatRate};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::acceptance::QuoteAcceptance;
use crate::extras::LineKind;
use crate::kind::{DocumentKind, DocumentStatus};
use crate::relation::{ConvertedTo, CreditNoteEntry, RelatedDocument};
use crate::source::DocumentSourceTotals;
use crate::tiers::{Tier, TierMode};
use crate::unit::Unit;
use crate::view::plain;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LineVat {
    pub category: String,
    pub basis_points: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TierInput {
    pub from_quantity: String,
    pub unit_price: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PeriodInput {
    #[schema(format = Date)]
    pub start: Option<String>,
    #[schema(format = Date)]
    pub end: Option<String>,
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LineInput {
    pub description: String,
    pub quantity: String,
    pub unit: String,
    pub unit_price: String,
    pub vat: LineVat,
    pub kind: Option<String>,
    pub optional: Option<bool>,
    pub tiers: Option<Vec<TierInput>>,
    pub details: Option<String>,
    pub period: Option<PeriodInput>,
    pub tier_mode: Option<TierMode>,
}

impl LineInput {
    pub fn item(
        description: impl Into<String>,
        quantity: impl Into<String>,
        unit: impl Into<String>,
        unit_price: impl Into<String>,
        vat: LineVat,
    ) -> LineInput {
        LineInput {
            description: description.into(),
            quantity: quantity.into(),
            unit: unit.into(),
            unit_price: unit_price.into(),
            vat,
            kind: None,
            optional: None,
            tiers: None,
            details: None,
            period: None,
            tier_mode: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct HeaderInput {
    pub client_id: Uuid,
    pub locale: Option<String>,
    pub discount_basis_points: Option<u32>,
    pub notes: Option<String>,
    pub buyer_reference: Option<String>,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub intro: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct DocumentLine {
    pub id: Uuid,
    pub position: i32,
    pub description: String,
    pub quantity: String,
    pub unit: Unit,
    pub unit_price: String,
    pub vat: LineVat,
    pub net: String,
    pub kind: String,
    pub optional: bool,
    pub tiers: Vec<LineTier>,
    pub effective_unit_price: String,
    pub next_tier: Option<LineTier>,
    pub details: Option<String>,
    pub period: Option<LinePeriod>,
    pub tier_mode: TierMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct LinePeriod {
    #[schema(format = Date)]
    pub start: String,
    #[schema(format = Date)]
    pub end: Option<String>,
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct LineTier {
    pub from_quantity: String,
    pub unit_price: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct VatBreakdown {
    pub category: String,
    pub basis_points: u32,
    pub lines_net: String,
    pub allowance: String,
    pub taxable: String,
    pub tax: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DocumentTotals {
    pub lines_net: String,
    pub allowance_total: String,
    pub tax_exclusive: String,
    pub vat_total: String,
    pub payable: String,
    pub breakdown: Vec<VatBreakdown>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SnapshotAddress {
    pub street: Option<String>,
    pub postal_code: Option<String>,
    pub city: Option<String>,
    pub country_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SellerSnapshot {
    pub legal_name: String,
    pub address: SnapshotAddress,
    pub vat_number: Option<String>,
    pub coc_number: Option<String>,
    pub iban: Option<String>,
    pub bic: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub website: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BuyerSnapshot {
    pub name: String,
    pub kind: String,
    pub address: SnapshotAddress,
    pub vat_number: Option<String>,
    pub coc_number: Option<String>,
    pub email: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Document {
    pub id: Uuid,
    pub kind: DocumentKind,
    pub status: DocumentStatus,
    pub client_id: Uuid,
    pub locale: Locale,
    pub currency: String,
    pub discount_basis_points: Option<u32>,
    pub notes: Option<String>,
    pub buyer_reference: Option<String>,
    pub subject: Option<String>,
    pub intro: Option<String>,
    pub lines: Vec<DocumentLine>,
    pub totals: DocumentTotals,
    pub source_totals: Option<DocumentSourceTotals>,
    pub optional_lines_net: String,
    pub number: Option<String>,
    #[schema(format = Date)]
    pub issue_date: Option<String>,
    #[schema(format = Date)]
    pub due_date: Option<String>,
    #[schema(format = Date)]
    pub valid_until: Option<String>,
    #[schema(format = DateTime)]
    pub issued_at: Option<String>,
    pub seller: Option<SellerSnapshot>,
    pub buyer: Option<BuyerSnapshot>,
    pub related: Option<RelatedDocument>,
    pub credit_notes: Vec<CreditNoteEntry>,
    pub credited_total: Option<String>,
    pub open_total: Option<String>,
    pub converted_to: Option<ConvertedTo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<QuoteAcceptance>,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime)]
    pub updated_at: String,
    pub version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct DocumentSummary {
    pub id: Uuid,
    pub kind: DocumentKind,
    pub status: DocumentStatus,
    pub client_id: Uuid,
    pub client_name: String,
    pub locale: Locale,
    pub currency: String,
    pub payable: String,
    pub number: Option<String>,
    #[schema(format = Date)]
    pub issue_date: Option<String>,
    pub related_document_id: Option<Uuid>,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime)]
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct DocumentPage {
    pub documents: Vec<DocumentSummary>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct DocumentRow {
    pub(crate) id: Uuid,
    #[sqlx(try_from = "String")]
    pub(crate) kind: DocumentKind,
    #[sqlx(try_from = "String")]
    pub(crate) status: DocumentStatus,
    pub(crate) client_id: Uuid,
    #[sqlx(try_from = "String")]
    pub(crate) locale: Locale,
    pub(crate) currency: String,
    pub(crate) discount_basis_points: Option<i32>,
    pub(crate) notes: Option<String>,
    pub(crate) buyer_reference: Option<String>,
    pub(crate) subject: Option<String>,
    pub(crate) intro: Option<String>,
    pub(crate) number: Option<String>,
    pub(crate) issue_date: Option<String>,
    pub(crate) due_date: Option<String>,
    pub(crate) valid_until: Option<String>,
    pub(crate) issued_at: Option<String>,
    pub(crate) seller: Option<String>,
    pub(crate) buyer: Option<String>,
    pub(crate) source_tax_exclusive: Option<Decimal>,
    pub(crate) source_vat_total: Option<Decimal>,
    pub(crate) source_payable: Option<Decimal>,
    pub(crate) created_at: String,
    pub(crate) updated_at: String,
    pub(crate) version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct StoredRow {
    #[sqlx(flatten)]
    pub(crate) row: DocumentRow,
    pub(crate) frozen_totals: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct LineRow {
    pub(crate) id: Uuid,
    pub(crate) document_id: Uuid,
    pub(crate) position: i32,
    pub(crate) description: String,
    pub(crate) quantity: Decimal,
    #[sqlx(try_from = "String")]
    pub(crate) unit: Unit,
    pub(crate) unit_price: Decimal,
    pub(crate) vat_category: String,
    pub(crate) vat_basis_points: i32,
    pub(crate) kind: String,
    pub(crate) optional: bool,
    pub(crate) details: Option<String>,
    pub(crate) period_start: Option<String>,
    pub(crate) period_end: Option<String>,
    pub(crate) period_label: Option<String>,
    #[sqlx(try_from = "String")]
    pub(crate) tier_mode: TierMode,
    #[sqlx(skip)]
    pub(crate) tiers: Vec<TierRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct TierRow {
    pub(crate) line_id: Uuid,
    pub(crate) from_quantity: Decimal,
    pub(crate) unit_price: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct SummaryRow {
    pub(crate) id: Uuid,
    #[sqlx(try_from = "String")]
    pub(crate) kind: DocumentKind,
    #[sqlx(try_from = "String")]
    pub(crate) status: DocumentStatus,
    pub(crate) client_id: Uuid,
    pub(crate) client_name: String,
    #[sqlx(try_from = "String")]
    pub(crate) locale: Locale,
    pub(crate) currency: String,
    pub(crate) discount_basis_points: Option<i32>,
    pub(crate) frozen_payable: Option<Decimal>,
    pub(crate) number: Option<String>,
    pub(crate) issue_date: Option<String>,
    pub(crate) related_document_id: Option<Uuid>,
    pub(crate) created_at: String,
    pub(crate) updated_at: String,
}

pub(crate) const DOCUMENT_COLUMNS: &str = "id, kind, status, client_id, locale, currency, \
     discount_basis_points, notes, buyer_reference, subject, intro, number, \
     to_char(issue_date, 'YYYY-MM-DD') AS issue_date, \
     to_char(due_date, 'YYYY-MM-DD') AS due_date, \
     to_char(valid_until, 'YYYY-MM-DD') AS valid_until, \
     to_char(issued_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS issued_at, \
     seller::text AS seller, buyer::text AS buyer, \
     source_tax_exclusive, source_vat_total, source_payable, \
     frozen_totals::text AS frozen_totals, \
     to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS created_at, \
     to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS updated_at, \
     version";

pub(crate) const LINE_COLUMNS: &str = "id, document_id, position, description, quantity, unit, \
     unit_price, vat_category, vat_basis_points, kind, optional, details, \
     to_char(period_start, 'YYYY-MM-DD') AS period_start, \
     to_char(period_end, 'YYYY-MM-DD') AS period_end, period_label, tier_mode";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Period {
    pub start: Date,
    pub end: Option<Date>,
    pub label: Option<String>,
}

impl Period {
    pub fn audit(&self) -> Value {
        json!({
            "start": self.start.to_string(),
            "end": self.end.map(|end| end.to_string()),
            "label": self.label,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidLine {
    pub description: String,
    pub quantity: Quantity,
    pub unit: Unit,
    pub unit_price: UnitPrice,
    pub vat: VatRate,
    pub kind: LineKind,
    pub optional: bool,
    pub tiers: Vec<Tier>,
    pub details: Option<String>,
    pub period: Option<Period>,
    pub tier_mode: TierMode,
}

impl ValidLine {
    pub(crate) fn period_columns(&self) -> (Option<String>, Option<String>, Option<String>) {
        match &self.period {
            None => (None, None, None),
            Some(period) => (
                Some(period.start.to_string()),
                period.end.map(|end| end.to_string()),
                period.label.clone(),
            ),
        }
    }

    pub fn audit(&self) -> Value {
        json!({
            "description": self.description,
            "quantity": plain(self.quantity.value()),
            "unit": self.unit,
            "unit_price": plain(self.unit_price.amount()),
            "vat": {
                "category": self.vat.category().code(),
                "basis_points": self.vat.basis_points(),
            },
            "kind": self.kind.as_str(),
            "optional": self.optional,
            "tiers": self.tiers.iter().map(Tier::audit).collect::<Vec<_>>(),
            "details": self.details,
            "period": self.period.as_ref().map(Period::audit),
            "tier_mode": self.tier_mode.as_str(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ValidHeader {
    pub client_id: Uuid,
    pub locale: Option<Locale>,
    pub discount_basis_points: Option<u32>,
    pub notes: Option<String>,
    pub subject: Option<String>,
    pub intro: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientInfo {
    pub archived: bool,
    pub document_locale: Locale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedHeader {
    pub client_id: Uuid,
    pub locale: Locale,
    pub discount_basis_points: Option<u32>,
    pub notes: Option<String>,
    pub subject: Option<String>,
    pub intro: Option<String>,
}
