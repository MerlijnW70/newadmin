use db::DbError;
use inbox::Endpoint;
use kernel::TenantId;
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::participant::{NL_KVK, NL_VAT};

pub const UNREADABLE: &str = "inbox_unreadable";
pub const RECEIVER_UNKNOWN: &str = "peppol_receiver_unknown";
pub const RECEIVER_AMBIGUOUS: &str = "peppol_receiver_ambiguous";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Tenant(TenantId),
    Unroutable(&'static str),
}

const ROUTE_SQL: &str = "SELECT id FROM organizations \
     WHERE ($1 = $3 AND lower(coc_number) = lower($2)) \
     OR ($1 = $4 AND lower(vat_number) = lower($2)) \
     ORDER BY id LIMIT 2";

pub async fn route(conn: &mut PgConnection, endpoint: &Endpoint) -> Result<Route, DbError> {
    let (scheme, value) = endpoint;
    let found: Vec<Uuid> = sqlx::query_scalar(ROUTE_SQL)
        .bind(scheme)
        .bind(value)
        .bind(NL_KVK)
        .bind(NL_VAT)
        .fetch_all(conn)
        .await?;
    Ok(match found[..] {
        [] => Route::Unroutable(RECEIVER_UNKNOWN),
        [tenant] => Route::Tenant(TenantId::from_uuid(tenant)),
        _ => Route::Unroutable(RECEIVER_AMBIGUOUS),
    })
}

pub async fn record_unroutable(
    conn: &mut PgConnection,
    message_id: &str,
    receiver: Option<&Endpoint>,
    reason: &'static str,
    raw_sha256: &[u8],
) -> Result<(), DbError> {
    sqlx::query(
        "INSERT INTO peppol_unroutable (message_id, receiver_scheme, receiver_value, reason, \
         raw_sha256) VALUES ($1, $2, $3, $4, $5) ON CONFLICT (message_id) DO NOTHING",
    )
    .bind(message_id)
    .bind(receiver.map(|(scheme, _)| scheme.as_str()))
    .bind(receiver.map(|(_, value)| value.as_str()))
    .bind(reason)
    .bind(raw_sha256)
    .execute(conn)
    .await?;
    Ok(())
}
