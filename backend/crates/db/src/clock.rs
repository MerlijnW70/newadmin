use kernel::date::{BUSINESS_TZ, Date};
use kernel::{AppError, AppResult};
use sqlx::PgConnection;

use crate::DbError;

pub fn business_date(timestamp: &str) -> String {
    format!("({timestamp} AT TIME ZONE '{BUSINESS_TZ}')::date")
}

pub fn business_start(date: &str) -> String {
    format!("({date})::timestamp AT TIME ZONE '{BUSINESS_TZ}'")
}

pub async fn today(conn: &mut PgConnection) -> AppResult<Date> {
    let sql = format!("SELECT to_char({}, 'YYYY-MM-DD')", business_date("now()"));
    let text: String = sqlx::query_scalar(&sql)
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    Date::parse(&text).ok_or_else(|| AppError::Internal(format!("unsupported date {text}")))
}
