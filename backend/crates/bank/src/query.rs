use std::collections::HashMap;

use db::{Db, DbError};
use documents::{DocumentKind, DocumentRelation, DocumentStatus, amounts_due};
use kernel::money::round_to_cents;
use kernel::page::{Offset, PageSize};
use kernel::{AppError, AppResult, TenantId, UserId};
use rust_decimal::Decimal;
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::matcher::{auto_matchable, suggest};
use crate::model::{
    BankStatement, BankTransaction, INVALID_STATUS, OpenItem, STATUSES, StatementCounts,
    TransactionsPage, TransactionsQuery, TxFacts, UNMATCHED, plain,
};

pub const PAGE_SIZE: PageSize = PageSize::new(50, 200);

pub(crate) const TIMESTAMP: &str = "'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'";

pub(crate) const TRANSACTION_COLUMNS: &str = "id, statement_id, position, \
     to_char(booking_date, 'YYYY-MM-DD') AS booking_date, \
     to_char(value_date, 'YYYY-MM-DD') AS value_date, amount, counterparty_name, \
     counterparty_iban, remittance, structured_ref, end_to_end_id, bank_ref, status, \
     ignore_reason, decided_by, \
     to_char(decided_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS decided_at";

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct TransactionRow {
    pub(crate) id: Uuid,
    pub(crate) statement_id: Uuid,
    pub(crate) position: i32,
    pub(crate) booking_date: String,
    pub(crate) value_date: Option<String>,
    pub(crate) amount: Decimal,
    pub(crate) counterparty_name: Option<String>,
    pub(crate) counterparty_iban: Option<String>,
    pub(crate) remittance: Option<String>,
    pub(crate) structured_ref: Option<String>,
    pub(crate) end_to_end_id: Option<String>,
    pub(crate) bank_ref: Option<String>,
    pub(crate) status: String,
    pub(crate) ignore_reason: Option<String>,
    pub(crate) decided_by: Option<Uuid>,
    pub(crate) decided_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
struct DocumentRow {
    id: Uuid,
    number: String,
    client_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
struct StatementRow {
    id: Uuid,
    account_iban: String,
    statement_ref: String,
    from_date: Option<String>,
    to_date: Option<String>,
    opening_balance: Option<Decimal>,
    closing_balance: Option<Decimal>,
    file_sha256: String,
    imported_by: Uuid,
    created_at: String,
    unmatched: i64,
    matched: i64,
    ignored: i64,
}

pub(crate) fn decimal_cents(value: Decimal) -> AppResult<i64> {
    Ok(round_to_cents(value)?)
}

fn balance(value: Option<Decimal>) -> AppResult<Option<String>> {
    value
        .map(|value| Ok(plain(decimal_cents(value)?)))
        .transpose()
}

impl TransactionRow {
    pub(crate) fn cents(&self) -> AppResult<i64> {
        decimal_cents(self.amount)
    }

    pub(crate) fn facts(&self) -> AppResult<TxFacts<'_>> {
        Ok(TxFacts {
            amount: self.cents()?,
            remittance: self.remittance.as_deref(),
            structured_ref: self.structured_ref.as_deref(),
            counterparty_name: self.counterparty_name.as_deref(),
        })
    }

    pub(crate) fn view(
        self,
        payment_ids: Vec<Uuid>,
        open: &[OpenItem],
    ) -> AppResult<BankTransaction> {
        let suggestions = if self.status == UNMATCHED {
            suggest(&self.facts()?, open)
        } else {
            Vec::new()
        };
        Ok(BankTransaction {
            id: self.id,
            statement_id: self.statement_id,
            position: self.position,
            amount: plain(self.cents()?),
            booking_date: self.booking_date,
            value_date: self.value_date,
            counterparty_name: self.counterparty_name,
            counterparty_iban: self.counterparty_iban,
            remittance: self.remittance,
            structured_ref: self.structured_ref,
            end_to_end_id: self.end_to_end_id,
            bank_ref: self.bank_ref,
            status: self.status,
            ignore_reason: self.ignore_reason,
            decided_by: self.decided_by.map(UserId::from_uuid),
            decided_at: self.decided_at,
            auto_matchable: auto_matchable(&suggestions),
            payment_ids,
            suggestions,
        })
    }
}

async fn paid(conn: &mut PgConnection, ids: &[Uuid]) -> AppResult<HashMap<Uuid, i64>> {
    let sums: Vec<(Uuid, Decimal)> = sqlx::query_as(
        "SELECT document_id, SUM(amount) FROM payments \
         WHERE voided_at IS NULL AND document_id = ANY($1) GROUP BY document_id",
    )
    .bind(ids)
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    sums.into_iter()
        .map(|(id, amount)| Ok((id, decimal_cents(amount)?)))
        .collect()
}

async fn credit_numbers(
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> AppResult<HashMap<Uuid, Vec<String>>> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT related_document_id, number FROM documents \
         WHERE related_document_id = ANY($1) AND relation = $2 AND kind = $3 \
         AND status = $4 AND number IS NOT NULL ORDER BY number, id",
    )
    .bind(ids)
    .bind(DocumentRelation::Credits.as_str())
    .bind(DocumentKind::CreditNote.as_str())
    .bind(DocumentStatus::Issued.as_str())
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    let mut grouped: HashMap<Uuid, Vec<String>> = HashMap::new();
    for (invoice, number) in rows {
        grouped.entry(invoice).or_default().push(number);
    }
    Ok(grouped)
}

pub async fn open_items(conn: &mut PgConnection) -> AppResult<Vec<OpenItem>> {
    let rows: Vec<DocumentRow> = sqlx::query_as(
        "SELECT d.id, d.number, c.name AS client_name \
         FROM documents d JOIN clients c ON c.id = d.client_id \
         WHERE d.kind = $1 AND d.status IN ($2, $3) AND d.number IS NOT NULL \
         ORDER BY d.number, d.id",
    )
    .bind(DocumentKind::Invoice.as_str())
    .bind(DocumentStatus::Issued.as_str())
    .bind(DocumentStatus::Imported.as_str())
    .fetch_all(&mut *conn)
    .await
    .map_err(DbError::from)?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let invoices = amounts_due(&mut *conn, &ids).await?;
    let paid = paid(&mut *conn, &ids).await?;
    let mut credits = credit_numbers(&mut *conn, &ids).await?;
    let mut open = Vec::new();
    for row in rows {
        let due = invoices.get(&row.id).map(|money| money.cents());
        let outstanding = due.unwrap_or_default() - paid.get(&row.id).copied().unwrap_or_default();
        if outstanding != 0 {
            open.push(OpenItem {
                document_id: row.id,
                number: row.number,
                client_name: row.client_name,
                outstanding,
                credit_numbers: credits.remove(&row.id).unwrap_or_default(),
            });
        }
    }
    Ok(open)
}

pub(crate) async fn payment_ids(
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> AppResult<HashMap<Uuid, Vec<Uuid>>> {
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT m.transaction_id, m.payment_id FROM bank_matches m \
         JOIN payments p ON p.id = m.payment_id \
         WHERE m.transaction_id = ANY($1) ORDER BY p.seq, p.id",
    )
    .bind(ids)
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    let mut grouped: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for (transaction, payment) in rows {
        grouped.entry(transaction).or_default().push(payment);
    }
    Ok(grouped)
}

pub(crate) async fn transaction_row(
    conn: &mut PgConnection,
    id: Uuid,
    lock: bool,
) -> AppResult<TransactionRow> {
    let suffix = if lock { " FOR UPDATE" } else { "" };
    let sql = format!("SELECT {TRANSACTION_COLUMNS} FROM bank_transactions WHERE id = $1{suffix}");
    let row: Option<TransactionRow> = sqlx::query_as(&sql)
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(DbError::from)?;
    row.ok_or(AppError::NotFound)
}

pub(crate) async fn transaction_view(
    conn: &mut PgConnection,
    id: Uuid,
) -> AppResult<BankTransaction> {
    let row = transaction_row(&mut *conn, id, false).await?;
    let mut ids = payment_ids(&mut *conn, &[id]).await?;
    let open = open_items(&mut *conn).await?;
    row.view(ids.remove(&id).unwrap_or_default(), &open)
}

pub async fn list_statements(db: &Db, tenant: TenantId) -> AppResult<Vec<BankStatement>> {
    let mut tx = db.tenant_tx(tenant).await?;
    let sql = format!(
        "SELECT s.id, s.account_iban, s.statement_ref, \
         to_char(s.from_date, 'YYYY-MM-DD') AS from_date, \
         to_char(s.to_date, 'YYYY-MM-DD') AS to_date, s.opening_balance, s.closing_balance, \
         s.file_sha256, s.imported_by, \
         to_char(s.created_at AT TIME ZONE 'UTC', {TIMESTAMP}) AS created_at, \
         count(t.id) FILTER (WHERE t.status = 'unmatched') AS unmatched, \
         count(t.id) FILTER (WHERE t.status = 'matched') AS matched, \
         count(t.id) FILTER (WHERE t.status = 'ignored') AS ignored \
         FROM bank_statements s LEFT JOIN bank_transactions t ON t.statement_id = s.id \
         GROUP BY s.id ORDER BY s.seq DESC, s.statement_ref DESC, s.id DESC"
    );
    let rows: Vec<StatementRow> = sqlx::query_as(&sql)
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    rows.into_iter()
        .map(|row| {
            Ok(BankStatement {
                id: row.id,
                account_iban: row.account_iban,
                statement_ref: row.statement_ref,
                from_date: row.from_date,
                to_date: row.to_date,
                opening_balance: balance(row.opening_balance)?,
                closing_balance: balance(row.closing_balance)?,
                file_sha256: row.file_sha256,
                imported_by: UserId::from_uuid(row.imported_by),
                created_at: row.created_at,
                counts: StatementCounts {
                    unmatched: row.unmatched,
                    matched: row.matched,
                    ignored: row.ignored,
                },
            })
        })
        .collect()
}

pub fn check_status(status: Option<&str>) -> AppResult<()> {
    match status {
        Some(status) if !STATUSES.contains(&status) => Err(AppError::BadRequest {
            code: INVALID_STATUS,
            message: "Status must be unmatched, matched or ignored".into(),
        }),
        _ => Ok(()),
    }
}

pub async fn list_transactions(
    db: &Db,
    tenant: TenantId,
    query: TransactionsQuery,
) -> AppResult<TransactionsPage> {
    check_status(query.status.as_deref())?;
    let mut tx = db.tenant_tx(tenant).await?;
    let conn = tx.conn();
    let sql = format!(
        "SELECT {TRANSACTION_COLUMNS} FROM bank_transactions \
         WHERE ($1::text IS NULL OR status = $1) AND ($2::uuid IS NULL OR statement_id = $2) \
         ORDER BY booking_date, position, statement_id, id"
    );
    let rows: Vec<TransactionRow> = sqlx::query_as(&sql)
        .bind(query.status)
        .bind(query.statement_id)
        .fetch_all(&mut *conn)
        .await
        .map_err(DbError::from)?;
    let count = rows.len();
    let page: Vec<TransactionRow> = rows
        .into_iter()
        .skip(Offset::new(query.offset).rows())
        .take(PAGE_SIZE.limit(query.limit).rows())
        .collect();
    let ids: Vec<Uuid> = page.iter().map(|row| row.id).collect();
    let mut payments = payment_ids(&mut *conn, &ids).await?;
    let open = open_items(&mut *conn).await?;
    tx.commit().await?;
    let items = page
        .into_iter()
        .map(|row| {
            let linked = payments.remove(&row.id).unwrap_or_default();
            row.view(linked, &open)
        })
        .collect::<AppResult<Vec<_>>>()?;
    Ok(TransactionsPage { items, count })
}
