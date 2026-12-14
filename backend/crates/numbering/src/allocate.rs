use db::DbError;
use kernel::{AppResult, TenantId};
use sqlx::PgConnection;

use documents::DocumentKind;

use crate::series::load_series;
use crate::template::{period_key, render};
use kernel::date::{Date, invalid_date};

pub fn series_key(kind: DocumentKind) -> &'static str {
    match kind {
        DocumentKind::Quote => DocumentKind::Quote.as_str(),
        DocumentKind::Invoice | DocumentKind::CreditNote => DocumentKind::Invoice.as_str(),
    }
}

pub async fn lock_series(
    conn: &mut PgConnection,
    tenant: TenantId,
    kind: DocumentKind,
) -> AppResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text || '/' || $2, 0))")
        .bind(tenant.as_uuid())
        .bind(series_key(kind))
        .execute(conn)
        .await
        .map_err(DbError::from)?;
    Ok(())
}

pub async fn allocate(
    conn: &mut PgConnection,
    tenant: TenantId,
    kind: DocumentKind,
    date: &str,
) -> AppResult<String> {
    let date = Date::parse(date).ok_or_else(|| invalid_date("date"))?;
    let series = load_series(&mut *conn, tenant, kind).await?;
    let period = period_key(series.reset, date);
    let value: i32 = sqlx::query_scalar(
        "INSERT INTO number_counters (organization_id, kind, period, last_value) \
         VALUES ($1, $2, $3, 1) \
         ON CONFLICT (organization_id, kind, period) \
         DO UPDATE SET last_value = number_counters.last_value + 1 \
         RETURNING last_value",
    )
    .bind(tenant.as_uuid())
    .bind(kind.as_str())
    .bind(&period)
    .fetch_one(conn)
    .await
    .map_err(DbError::from)?;
    Ok(render(&series.template, date, i64::from(value)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invoices_and_credit_notes_share_one_series_key() {
        assert_eq!(series_key(DocumentKind::Invoice), "invoice");
        assert_eq!(series_key(DocumentKind::CreditNote), "invoice");
        assert_eq!(series_key(DocumentKind::Quote), "quote");
    }
}
