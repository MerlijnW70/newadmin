use db::DbError;
use kernel::{AppResult, TenantId};
use sqlx::PgConnection;

use crate::date::{invalid_date, parse_date};
use crate::series::{Kind, load_series};
use crate::template::{period_key, render};

pub async fn allocate(
    conn: &mut PgConnection,
    tenant: TenantId,
    kind: &str,
    date: &str,
) -> AppResult<String> {
    let kind = Kind::parse(kind)?;
    let date = parse_date(date).ok_or_else(|| invalid_date("date"))?;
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
