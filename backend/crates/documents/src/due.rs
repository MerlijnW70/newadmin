use std::collections::HashMap;

use db::DbError;
use kernel::AppResult;
use kernel::money::{Currency, Money, round_to_cents};
use rust_decimal::Decimal;
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::model::LineRow;
use crate::relation::{CREDITS, INVOICE, ISSUED};
use crate::view::{load_lines, payable_amount};

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct DueRow {
    pub(crate) id: Uuid,
    pub(crate) discount_basis_points: Option<i32>,
    pub(crate) source_payable: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct CreditedRow {
    pub(crate) id: Uuid,
    pub(crate) invoice_id: Uuid,
    pub(crate) discount_basis_points: Option<i32>,
}

fn grouped(lines: Vec<LineRow>) -> HashMap<Uuid, Vec<LineRow>> {
    let mut grouped: HashMap<Uuid, Vec<LineRow>> = HashMap::new();
    for line in lines {
        grouped.entry(line.document_id).or_default().push(line);
    }
    grouped
}

fn payable_in(
    lines: &HashMap<Uuid, Vec<LineRow>>,
    id: Uuid,
    discount: Option<i32>,
) -> AppResult<Money> {
    let own = lines.get(&id).map(Vec::as_slice).unwrap_or_default();
    payable_amount(discount, own)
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
        let payable = payable_in(&lines, credit.id, credit.discount_basis_points)?;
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
                let payable = payable_in(&lines, row.id, row.discount_basis_points)?;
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
        "SELECT id, discount_basis_points, source_payable FROM documents \
         WHERE id = ANY($1) AND kind = $2",
    )
    .bind(ids)
    .bind(INVOICE)
    .fetch_all(&mut *conn)
    .await
    .map_err(DbError::from)?;
    let credits: Vec<CreditedRow> = sqlx::query_as(
        "SELECT id, related_document_id AS invoice_id, discount_basis_points FROM documents \
         WHERE related_document_id = ANY($1) AND relation = $2 AND status = $3",
    )
    .bind(ids)
    .bind(CREDITS)
    .bind(ISSUED)
    .fetch_all(&mut *conn)
    .await
    .map_err(DbError::from)?;
    let mut all: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    all.extend(credits.iter().map(|credit| credit.id));
    let lines = load_lines(conn, &all).await?;
    compute(rows, credits, lines)
}
