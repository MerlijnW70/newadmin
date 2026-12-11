use std::collections::HashMap;

use db::{Db, DbError};
use documents::{INVOICE, ISSUED, amounts_due};
use kernel::money::{Currency, Money, round_to_cents};
use kernel::{AppError, AppResult, TenantId};
use numbering::{Date, parse_date};
use rust_decimal::Decimal;
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::model::{
    DocumentPayments, PAYMENT_COLUMNS, PaymentRow, Receivable, ReceivablesPage, ReceivablesQuery,
};
use crate::status::{check_filter, matches, summarize};

pub const IMPORTED: &str = "imported";
pub const DEFAULT_LIMIT: i64 = 50;
pub const MAX_LIMIT: i64 = 200;

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
struct Target {
    kind: String,
    status: String,
    due_date: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct ReceivableRow {
    pub(crate) id: Uuid,
    pub(crate) number: String,
    pub(crate) client_id: Uuid,
    pub(crate) client_name: String,
    pub(crate) issue_date: String,
    pub(crate) due_date: Option<String>,
}

pub fn is_payable(kind: &str, status: &str) -> bool {
    kind == INVOICE && (status == ISSUED || status == IMPORTED)
}

pub fn clamp_limit(limit: Option<i64>) -> usize {
    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    usize::try_from(limit).unwrap_or_default()
}

pub fn clamp_offset(offset: Option<i64>) -> usize {
    usize::try_from(offset.unwrap_or_default().max(0)).unwrap_or_default()
}

fn stored_date(text: Option<&str>) -> AppResult<Option<Date>> {
    text.map(|text| {
        parse_date(text).ok_or_else(|| AppError::Internal(format!("unsupported date {text}")))
    })
    .transpose()
}

fn money(value: Decimal) -> AppResult<Money> {
    Ok(Money::from_cents(round_to_cents(value)?, Currency::Eur))
}

pub(crate) async fn today(conn: &mut PgConnection) -> AppResult<Date> {
    let text: String = sqlx::query_scalar(
        "SELECT to_char((now() AT TIME ZONE 'Europe/Amsterdam')::date, 'YYYY-MM-DD')",
    )
    .fetch_one(conn)
    .await
    .map_err(DbError::from)?;
    stored_date(Some(&text))?.ok_or_else(|| AppError::Internal("no date".into()))
}

async fn target(conn: &mut PgConnection, id: Uuid) -> AppResult<Target> {
    let found: Option<Target> = sqlx::query_as(
        "SELECT kind, status, to_char(due_date, 'YYYY-MM-DD') AS due_date \
         FROM documents WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    found.ok_or(AppError::NotFound)
}

pub(crate) async fn payable_target(conn: &mut PgConnection, id: Uuid) -> AppResult<bool> {
    let found = target(conn, id).await?;
    Ok(is_payable(&found.kind, &found.status))
}

pub async fn document_payments(
    db: &Db,
    tenant: TenantId,
    document_id: Uuid,
) -> AppResult<DocumentPayments> {
    let mut tx = db.tenant_tx(tenant).await?;
    let conn = tx.conn();
    let found = target(&mut *conn, document_id).await?;
    if !is_payable(&found.kind, &found.status) {
        return Err(AppError::NotFound);
    }
    let sql = format!(
        "SELECT {PAYMENT_COLUMNS} FROM payments WHERE document_id = $1 \
         ORDER BY paid_on, created_at, id"
    );
    let rows: Vec<PaymentRow> = sqlx::query_as(&sql)
        .bind(document_id)
        .fetch_all(&mut *conn)
        .await
        .map_err(DbError::from)?;
    let counted = rows.iter().filter(|row| row.voided_at.is_none());
    let amounts = counted.map(|row| money(row.amount));
    let paid = Money::sum(amounts.collect::<AppResult<Vec<_>>>()?, Currency::Eur)?;
    let due = amounts_due(&mut *conn, &[document_id]).await?;
    let due = due.get(&document_id).copied().ok_or(AppError::NotFound)?;
    let today = today(&mut *conn).await?;
    let summary = summarize(due, paid, stored_date(found.due_date.as_deref())?, today);
    tx.commit().await?;
    Ok(DocumentPayments {
        payments: rows.into_iter().map(PaymentRow::view).collect(),
        summary,
    })
}

pub(crate) struct Inputs {
    pub(crate) due: HashMap<Uuid, Money>,
    pub(crate) paid: HashMap<Uuid, Money>,
    pub(crate) today: Date,
}

fn item(row: ReceivableRow, inputs: &Inputs) -> AppResult<(Receivable, Money)> {
    let zero = Money::zero(Currency::Eur);
    let due = inputs.due.get(&row.id).copied().unwrap_or(zero);
    let paid = inputs.paid.get(&row.id).copied().unwrap_or(zero);
    let due_date = stored_date(row.due_date.as_deref())?;
    let summary = summarize(due, paid, due_date, inputs.today);
    let outstanding = due.checked_sub(paid)?;
    let receivable = Receivable {
        document_id: row.id,
        number: row.number,
        client_id: row.client_id,
        client_name: row.client_name,
        issue_date: row.issue_date,
        due_date: row.due_date,
        due: summary.due,
        paid: summary.paid,
        outstanding: summary.outstanding,
        status: summary.status,
        overdue: summary.overdue,
        days_overdue: summary.days_overdue,
    };
    Ok((receivable, outstanding))
}

pub(crate) fn page(
    rows: Vec<ReceivableRow>,
    inputs: &Inputs,
    query: &ReceivablesQuery,
    filter: &str,
) -> AppResult<ReceivablesPage> {
    let mut found = Vec::new();
    for row in rows {
        let (receivable, outstanding) = item(row, inputs)?;
        if matches(filter, &receivable.status, receivable.overdue) {
            found.push((receivable, outstanding));
        }
    }
    found.sort_by(|(a, _), (b, _)| {
        let key = |r: &Receivable| (r.due_date.is_none(), r.due_date.clone(), r.number.clone());
        key(a).cmp(&key(b))
    });
    let mut total_outstanding = Money::zero(Currency::Eur);
    let mut total_overdue = Money::zero(Currency::Eur);
    for (receivable, outstanding) in &found {
        total_outstanding = total_outstanding.checked_add(*outstanding)?;
        if receivable.overdue {
            total_overdue = total_overdue.checked_add(*outstanding)?;
        }
    }
    let count = found.len();
    let items = found
        .into_iter()
        .map(|(receivable, _)| receivable)
        .skip(clamp_offset(query.offset))
        .take(clamp_limit(query.limit))
        .collect();
    Ok(ReceivablesPage {
        items,
        count,
        total_outstanding: total_outstanding.to_plain_string(),
        total_overdue: total_overdue.to_plain_string(),
    })
}

async fn paid_sums(conn: &mut PgConnection, ids: &[Uuid]) -> AppResult<HashMap<Uuid, Money>> {
    let sums: Vec<(Uuid, Decimal)> = sqlx::query_as(
        "SELECT document_id, SUM(amount) FROM payments \
         WHERE voided_at IS NULL AND document_id = ANY($1) GROUP BY document_id",
    )
    .bind(ids)
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    sums.into_iter()
        .map(|(id, amount)| Ok((id, money(amount)?)))
        .collect()
}

pub async fn receivables(
    db: &Db,
    tenant: TenantId,
    query: ReceivablesQuery,
) -> AppResult<ReceivablesPage> {
    let filter = check_filter(query.status.clone())?;
    let mut tx = db.tenant_tx(tenant).await?;
    let conn = tx.conn();
    let rows: Vec<ReceivableRow> = sqlx::query_as(
        "SELECT d.id, d.number, d.client_id, c.name AS client_name, \
         to_char(d.issue_date, 'YYYY-MM-DD') AS issue_date, \
         to_char(d.due_date, 'YYYY-MM-DD') AS due_date \
         FROM documents d JOIN clients c ON c.id = d.client_id \
         WHERE d.kind = $1 AND d.status IN ($2, $3) AND ($4::uuid IS NULL OR d.client_id = $4)",
    )
    .bind(INVOICE)
    .bind(ISSUED)
    .bind(IMPORTED)
    .bind(query.client_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(DbError::from)?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let inputs = Inputs {
        paid: paid_sums(&mut *conn, &ids).await?,
        due: amounts_due(&mut *conn, &ids).await?,
        today: today(&mut *conn).await?,
    };
    tx.commit().await?;
    page(rows, &inputs, &query, &filter)
}
