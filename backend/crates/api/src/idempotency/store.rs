use std::time::Duration;

use db::{Db, DbError};
use kernel::{AppResult, TenantId, UserId};
use serde_json::{Map, Value};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::idempotency::{Refusal, stored_body};

pub const STORED_HEADERS: [&str; 2] = ["content-type", "location"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyScope<'a> {
    pub tenant: TenantId,
    pub user: UserId,
    pub key: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Claimed {
    Run(Uuid),
    Replay(StoredResponse),
    Refused(Refusal),
}

type Existing = (
    Uuid,
    Vec<u8>,
    String,
    bool,
    bool,
    Option<i64>,
    Option<i32>,
    Option<Value>,
    Option<Vec<u8>>,
);

async fn insert(
    conn: &mut PgConnection,
    scope: KeyScope<'_>,
    fingerprint: &[u8; 32],
    lease: Duration,
) -> AppResult<Option<Uuid>> {
    let id = sqlx::query_scalar(
        "INSERT INTO idempotency_keys (tenant_id, user_id, key, fingerprint, status, locked_until) \
         VALUES ($1, $2, $3, $4, 'in_progress', now() + make_interval(secs => $5)) \
         ON CONFLICT (tenant_id, user_id, key) DO NOTHING RETURNING id",
    )
    .bind(scope.tenant.as_uuid())
    .bind(scope.user.as_uuid())
    .bind(scope.key)
    .bind(fingerprint.as_slice())
    .bind(lease.as_secs_f64())
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    Ok(id)
}

async fn existing(conn: &mut PgConnection, scope: KeyScope<'_>) -> AppResult<Option<Existing>> {
    let row = sqlx::query_as(
        "SELECT id, fingerprint, status, locked_until > now(), effect_committed_at IS NOT NULL, \
         audit_id, response_status, response_headers, response_body FROM idempotency_keys \
         WHERE tenant_id = $1 AND user_id = $2 AND key = $3 FOR UPDATE",
    )
    .bind(scope.tenant.as_uuid())
    .bind(scope.user.as_uuid())
    .bind(scope.key)
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    Ok(row)
}

async fn take_over(conn: &mut PgConnection, id: Uuid, lease: Duration) -> AppResult<()> {
    sqlx::query(
        "UPDATE idempotency_keys SET locked_until = now() + make_interval(secs => $2) \
         WHERE id = $1",
    )
    .bind(id)
    .bind(lease.as_secs_f64())
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

fn headers_of(stored: Option<Value>) -> Vec<(String, String)> {
    let Some(Value::Object(map)) = stored else {
        return Vec::new();
    };
    STORED_HEADERS
        .iter()
        .filter_map(|name| {
            let value = map.get(*name)?.as_str()?;
            Some((name.to_string(), value.to_string()))
        })
        .collect()
}

fn decide(row: Existing, fingerprint: &[u8; 32]) -> Result<Claimed, Uuid> {
    let (id, stored_print, status, leased, effect, audit_id, code, headers, body) = row;
    if stored_print != fingerprint.as_slice() {
        return Ok(Claimed::Refused(Refusal::KeyReused));
    }
    if status == "completed" {
        return Ok(match (code, body) {
            (Some(code), Some(body)) => Claimed::Replay(StoredResponse {
                status: u16::try_from(code).unwrap_or(500),
                headers: headers_of(headers),
                body,
            }),
            _ => Claimed::Refused(Refusal::ReplayUnavailable),
        });
    }
    if leased {
        return Ok(Claimed::Refused(Refusal::InProgress));
    }
    if effect {
        return Ok(Claimed::Refused(Refusal::OutcomeUnknown(audit_id)));
    }
    Err(id)
}

pub async fn claim(
    db: &Db,
    scope: KeyScope<'_>,
    fingerprint: &[u8; 32],
    lease: Duration,
) -> AppResult<Claimed> {
    let mut tx = db.tenant_tx(scope.tenant).await?;
    let claimed = match insert(tx.conn(), scope, fingerprint, lease).await? {
        Some(id) => Claimed::Run(id),
        None => match existing(tx.conn(), scope).await? {
            None => Claimed::Refused(Refusal::InProgress),
            Some(row) => match decide(row, fingerprint) {
                Ok(claimed) => claimed,
                Err(id) => {
                    take_over(tx.conn(), id, lease).await?;
                    Claimed::Run(id)
                }
            },
        },
    };
    tx.commit().await?;
    Ok(claimed)
}

fn headers_value(headers: &[(String, String)]) -> Value {
    let map: Map<String, Value> = headers
        .iter()
        .filter(|(name, _)| STORED_HEADERS.contains(&name.as_str()))
        .map(|(name, value)| (name.clone(), Value::String(value.clone())))
        .collect();
    Value::Object(map)
}

async fn complete(conn: &mut PgConnection, id: Uuid, response: &StoredResponse) -> AppResult<()> {
    sqlx::query(
        "UPDATE idempotency_keys SET status = 'completed', response_status = $2, \
         response_headers = $3, response_body = $4 WHERE id = $1",
    )
    .bind(id)
    .bind(i32::from(response.status))
    .bind(headers_value(&response.headers))
    .bind(stored_body(&response.body))
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

async fn release(conn: &mut PgConnection, id: Uuid) -> AppResult<bool> {
    let deleted =
        sqlx::query("DELETE FROM idempotency_keys WHERE id = $1 AND effect_committed_at IS NULL")
            .bind(id)
            .execute(conn)
            .await
            .map_err(DbError::from)?;
    Ok(deleted.rows_affected() == 1)
}

pub async fn finish(
    db: &Db,
    tenant: TenantId,
    id: Uuid,
    response: &StoredResponse,
) -> AppResult<()> {
    let mut tx = db.tenant_tx(tenant).await?;
    let released = response.status >= 500 && release(tx.conn(), id).await?;
    if !released {
        complete(tx.conn(), id, response).await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use db::TestDb;

    use super::*;
    use crate::idempotency::MAX_STORED_BODY;

    const PRINT: [u8; 32] = [7; 32];
    const LEASE: Duration = Duration::from_secs(60);

    async fn world() -> (TestDb, TenantId, UserId) {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Fictional', 'fictional') \
                   RETURNING id";
        let tenant = TenantId::from_uuid(sqlx::query_scalar(sql).fetch_one(pool).await.unwrap());
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@example.com', 'Ann') \
                   RETURNING id";
        let user = UserId::from_uuid(sqlx::query_scalar(sql).fetch_one(pool).await.unwrap());
        (test_db, tenant, user)
    }

    fn response(status: u16, body: Vec<u8>) -> StoredResponse {
        let headers = [
            ("content-type", "application/json"),
            ("location", "/api/v1/fictional"),
            ("x-request-id", "dropped"),
        ];
        StoredResponse {
            status,
            headers: headers
                .map(|(n, v)| (n.to_string(), v.to_string()))
                .to_vec(),
            body,
        }
    }

    async fn run_id(db: &Db, scope: KeyScope<'_>) -> Uuid {
        let claimed = claim(db, scope, &PRINT, LEASE).await.unwrap();
        let id = match claimed {
            Claimed::Run(id) => Some(id),
            _ => None,
        };
        id.unwrap()
    }

    #[tokio::test]
    async fn a_server_error_frees_the_key_unless_the_effect_committed() {
        let (test_db, tenant, user) = world().await;
        let db = test_db.db();
        let scope = KeyScope {
            tenant,
            user,
            key: "retry",
        };
        let first = run_id(db, scope).await;
        finish(db, tenant, first, &response(500, b"{}".to_vec()))
            .await
            .unwrap();
        let second = run_id(db, scope).await;
        assert_ne!(first, second);
        let sql = "UPDATE idempotency_keys SET effect_committed_at = now()";
        sqlx::query(sql).execute(db.pool()).await.unwrap();
        let failed = response(503, b"{\"late\":true}".to_vec());
        finish(db, tenant, second, &failed).await.unwrap();
        let mut expected = failed;
        expected.headers.truncate(2);
        let replay = claim(db, scope, &PRINT, LEASE).await.unwrap();
        assert_eq!(replay, Claimed::Replay(expected));
        test_db.drop_db().await.unwrap();
    }

    #[tokio::test]
    async fn an_oversized_body_completes_without_a_replay() {
        let (test_db, tenant, user) = world().await;
        let db = test_db.db();
        let scope = KeyScope {
            tenant,
            user,
            key: "large",
        };
        let id = run_id(db, scope).await;
        let large = response(200, vec![b'x'; MAX_STORED_BODY + 1]);
        finish(db, tenant, id, &large).await.unwrap();
        let replay = claim(db, scope, &PRINT, LEASE).await.unwrap();
        assert_eq!(replay, Claimed::Refused(Refusal::ReplayUnavailable));
        test_db.drop_db().await.unwrap();
    }
}
