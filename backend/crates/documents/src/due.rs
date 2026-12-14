use std::collections::HashMap;

use db::DbError;
use kernel::AppResult;
use kernel::money::{Currency, Money, round_to_cents};
use rust_decimal::Decimal;
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::frozen::frozen_amount;
use crate::kind::{DocumentKind, DocumentRelation, DocumentStatus};
use crate::model::LineRow;
use crate::view::{load_lines, payable_amount};

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct DueRow {
    pub(crate) id: Uuid,
    #[sqlx(try_from = "String")]
    pub(crate) status: DocumentStatus,
    pub(crate) discount_basis_points: Option<i32>,
    pub(crate) source_payable: Option<Decimal>,
    pub(crate) frozen_payable: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct CreditedRow {
    pub(crate) invoice_id: Uuid,
    pub(crate) frozen_payable: Option<Decimal>,
}

fn grouped(lines: Vec<LineRow>) -> HashMap<Uuid, Vec<LineRow>> {
    let mut grouped: HashMap<Uuid, Vec<LineRow>> = HashMap::new();
    for line in lines {
        grouped.entry(line.document_id).or_default().push(line);
    }
    grouped
}

fn payable_in(lines: &HashMap<Uuid, Vec<LineRow>>, row: &DueRow) -> AppResult<Money> {
    if row.status != DocumentStatus::Draft {
        return frozen_amount(row.frozen_payable);
    }
    let own = lines.get(&row.id).map(Vec::as_slice).unwrap_or_default();
    payable_amount(row.discount_basis_points, own)
}

pub(crate) fn source_amount(value: Decimal) -> AppResult<Money> {
    Ok(Money::from_cents(round_to_cents(value)?, Currency::Eur))
}

pub(crate) fn compute(
    rows: Vec<DueRow>,
    credits: Vec<CreditedRow>,
    lines: Vec<LineRow>,
) -> AppResult<HashMap<Uuid, Money>> {
    let lines = grouped(lines);
    let mut credited: HashMap<Uuid, Money> = HashMap::new();
    for credit in credits {
        let payable = frozen_amount(credit.frozen_payable)?;
        let total = credited
            .entry(credit.invoice_id)
            .or_insert(Money::zero(Currency::Eur));
        *total = total.checked_add(payable)?;
    }
    let mut due = HashMap::new();
    for row in rows {
        let amount = match row.source_payable {
            Some(value) => source_amount(value)?,
            None => {
                let payable = payable_in(&lines, &row)?;
                let credit = credited.get(&row.id).copied();
                payable.checked_add(credit.unwrap_or(Money::zero(Currency::Eur)))?
            }
        };
        due.insert(row.id, amount);
    }
    Ok(due)
}

pub async fn amounts_due(conn: &mut PgConnection, ids: &[Uuid]) -> AppResult<HashMap<Uuid, Money>> {
    let rows: Vec<DueRow> = sqlx::query_as(
        "SELECT id, status, discount_basis_points, source_payable, \
         (frozen_totals->>'payable')::numeric AS frozen_payable FROM documents \
         WHERE id = ANY($1) AND kind = $2",
    )
    .bind(ids)
    .bind(DocumentKind::Invoice.as_str())
    .fetch_all(&mut *conn)
    .await
    .map_err(DbError::from)?;
    let credits: Vec<CreditedRow> = sqlx::query_as(
        "SELECT related_document_id AS invoice_id, \
         (frozen_totals->>'payable')::numeric AS frozen_payable FROM documents \
         WHERE related_document_id = ANY($1) AND relation = $2 AND status = $3",
    )
    .bind(ids)
    .bind(DocumentRelation::Credits.as_str())
    .bind(DocumentStatus::Issued.as_str())
    .fetch_all(&mut *conn)
    .await
    .map_err(DbError::from)?;
    let drafts: Vec<Uuid> = rows
        .iter()
        .filter(|row| row.status == DocumentStatus::Draft)
        .map(|row| row.id)
        .collect();
    let lines = load_lines(conn, &drafts).await?;
    compute(rows, credits, lines)
}
