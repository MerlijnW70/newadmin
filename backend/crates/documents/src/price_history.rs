use db::{Db, DbError};
use kernel::Code;
use kernel::codes::INVALID_LENGTH;
use kernel::money::UnitPrice;
use kernel::{AppError, AppResult, FieldError, TenantId};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::model::LineVat;
use crate::unit::{INVALID_UNIT, Unit};
use crate::view::plain;

pub const MAX_TEXT_CHARS: usize = 200;
pub const MIN_WORD_CHARS: usize = 3;
pub const DEFAULT_PRICE_LIMIT: i64 = 10;
pub const MAX_PRICE_LIMIT: i64 = 20;
pub const INVALID_LIMIT: Code = Code::new("invalid_limit");

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PriceQuery {
    pub text: String,
    pub client_id: Option<Uuid>,
    pub unit: Option<String>,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct PriceEntry {
    pub description: String,
    pub unit: Unit,
    pub unit_price: String,
    pub vat: LineVat,
    pub kind: String,
    pub document_id: Uuid,
    pub document_number: String,
    pub document_kind: String,
    #[schema(format = Date)]
    pub document_date: String,
    pub client_id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceFilter {
    pub words: Vec<String>,
    pub client_id: Option<Uuid>,
    pub unit: Option<Unit>,
    pub unit_price: Option<Decimal>,
    pub limit: i64,
}

#[derive(sqlx::FromRow)]
struct EntryRow {
    description: String,
    #[sqlx(try_from = "String")]
    unit: Unit,
    unit_price: Decimal,
    vat_category: String,
    vat_basis_points: i32,
    kind: String,
    document_id: Uuid,
    document_number: String,
    document_kind: String,
    document_date: String,
    client_id: Uuid,
}

const ENTRY_SQL: &str = "SELECT l.description, l.unit, l.unit_price, l.vat_category, \
     l.vat_basis_points, l.kind, d.id AS document_id, d.number AS document_number, \
     d.kind AS document_kind, to_char(d.issue_date, 'YYYY-MM-DD') AS document_date, d.client_id \
     FROM document_lines l JOIN documents d ON d.id = l.document_id \
     WHERE d.organization_id = $1 AND l.organization_id = $1 \
     AND ((d.kind = 'invoice' AND d.status = 'issued') \
     OR (d.kind = 'quote' AND d.status IN ('sent', 'accepted'))) \
     AND l.kind <> 'discount' \
     AND NOT EXISTS (SELECT 1 FROM unnest($2::text[]) AS w(word) \
     WHERE strpos(lower(l.description), lower(w.word)) = 0) \
     AND ($3::uuid IS NULL OR d.client_id = $3) \
     AND ($4::text IS NULL OR l.unit = $4) \
     AND ($5::numeric IS NULL OR l.unit_price = $5) \
     ORDER BY d.issue_date DESC, d.number DESC, l.position ASC LIMIT $6";

pub fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= MIN_WORD_CHARS)
        .map(str::to_lowercase)
        .collect()
}

fn field(field: &str, code: Code, message: &str) -> FieldError {
    FieldError {
        field: field.into(),
        code,
        detail: None,
        message: message.into(),
    }
}

pub fn price_filter(query: &PriceQuery) -> AppResult<PriceFilter> {
    let mut errors = Vec::new();
    let text = query.text.trim();
    if !(1..=MAX_TEXT_CHARS).contains(&text.chars().count()) {
        errors.push(field(
            "text",
            INVALID_LENGTH,
            "Text must be 1 to 200 characters",
        ));
    }
    let unit = query.unit.as_deref().map(Unit::parse);
    if unit == Some(None) {
        errors.push(field("unit", INVALID_UNIT, "Unit is not known"));
    }
    let limit = query.limit.unwrap_or(DEFAULT_PRICE_LIMIT);
    if !(1..=MAX_PRICE_LIMIT).contains(&limit) {
        errors.push(field("limit", INVALID_LIMIT, "Limit must be 1 to 20"));
    }
    if !errors.is_empty() {
        return Err(AppError::Validation { fields: errors });
    }
    Ok(PriceFilter {
        words: words(text),
        client_id: query.client_id,
        unit: unit.flatten(),
        unit_price: None,
        limit,
    })
}

fn entry(row: EntryRow) -> AppResult<PriceEntry> {
    let basis_points = u32::try_from(row.vat_basis_points)
        .map_err(|error| AppError::Internal(error.to_string()))?;
    Ok(PriceEntry {
        description: row.description,
        unit: row.unit,
        unit_price: plain(row.unit_price),
        vat: LineVat {
            category: row.vat_category,
            basis_points,
        },
        kind: row.kind,
        document_id: row.document_id,
        document_number: row.document_number,
        document_kind: row.document_kind,
        document_date: row.document_date,
        client_id: row.client_id,
    })
}

pub async fn find_prices(
    db: &Db,
    tenant: TenantId,
    filter: &PriceFilter,
) -> AppResult<Vec<PriceEntry>> {
    let mut tx = db.tenant_tx(tenant).await?;
    let rows: Vec<EntryRow> = sqlx::query_as(ENTRY_SQL)
        .bind(tenant.as_uuid())
        .bind(&filter.words)
        .bind(filter.client_id)
        .bind(filter.unit.map(|unit| unit.as_str()))
        .bind(filter.unit_price)
        .bind(filter.limit)
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    rows.into_iter().map(entry).collect()
}

pub async fn price_history(
    db: &Db,
    tenant: TenantId,
    query: PriceQuery,
) -> AppResult<Vec<PriceEntry>> {
    let filter = price_filter(&query)?;
    find_prices(db, tenant, &filter).await
}

pub async fn latest_at_price(
    db: &Db,
    tenant: TenantId,
    description: &str,
    unit: Unit,
    price: UnitPrice,
) -> AppResult<Option<PriceEntry>> {
    let filter = PriceFilter {
        words: words(description),
        client_id: None,
        unit: Some(unit),
        unit_price: Some(price.amount()),
        limit: 1,
    };
    Ok(find_prices(db, tenant, &filter).await?.into_iter().next())
}
