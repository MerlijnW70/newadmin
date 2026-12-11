use std::time::Duration;

use db::DbError;
use kernel::{AppError, UserId};
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::token::Token;

pub const CEREMONY_TTL: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CeremonyKind {
    Register,
    Authenticate,
    Reauth,
}

impl CeremonyKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CeremonyKind::Register => "register",
            CeremonyKind::Authenticate => "authenticate",
            CeremonyKind::Reauth => "reauth",
        }
    }
}

pub async fn store(
    conn: &mut PgConnection,
    kind: CeremonyKind,
    user: Option<UserId>,
    state: &Value,
) -> Result<Token, AppError> {
    let token = Token::generate();
    sqlx::query(
        "INSERT INTO webauthn_ceremonies (token_hash, user_id, kind, state, expires_at) \
         VALUES ($1, $2, $3, $4, now() + make_interval(secs => $5))",
    )
    .bind(token.hash().as_slice())
    .bind(user.map(|user| user.as_uuid()))
    .bind(kind.as_str())
    .bind(state)
    .bind(CEREMONY_TTL.as_secs_f64())
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(token)
}

type CeremonyRow = (Option<Uuid>, Value, bool);

pub async fn take(
    conn: &mut PgConnection,
    token: &Token,
    kind: CeremonyKind,
) -> Result<Option<(Option<UserId>, Value)>, AppError> {
    let row: Option<CeremonyRow> = sqlx::query_as(
        "DELETE FROM webauthn_ceremonies WHERE token_hash = $1 AND kind = $2 \
         RETURNING user_id, state, expires_at > now()",
    )
    .bind(token.hash().as_slice())
    .bind(kind.as_str())
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    Ok(row
        .filter(|(_, _, live)| *live)
        .map(|(user, state, _)| (user.map(UserId::from_uuid), state)))
}

#[cfg(test)]
mod tests {
    use db::TestDb;

    use super::*;
    use crate::events::prune;

    async fn expire(conn: &mut PgConnection, token: &Token, by: &str) {
        sqlx::query(&format!(
            "UPDATE webauthn_ceremonies SET expires_at = now() - interval '{by}' \
             WHERE token_hash = $1"
        ))
        .bind(token.hash().as_slice())
        .execute(conn)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn ceremonies_are_single_use_and_pruned_when_expired() {
        let test = TestDb::create().await.unwrap();
        let db = test.db();
        let mut conn = db.pool().acquire().await.unwrap();
        let ann: Uuid = sqlx::query_scalar(
            "INSERT INTO users (email, display_name) VALUES ('ann@example.com', 'Ann') \
             RETURNING id",
        )
        .fetch_one(&mut *conn)
        .await
        .unwrap();
        let ann = Some(UserId::from_uuid(ann));
        let live = store(
            &mut conn,
            CeremonyKind::Register,
            ann,
            &serde_json::json!({ "n": 1 }),
        )
        .await
        .unwrap();
        let open = store(
            &mut conn,
            CeremonyKind::Authenticate,
            None,
            &serde_json::json!({ "n": 2 }),
        )
        .await
        .unwrap();
        let ended = store(
            &mut conn,
            CeremonyKind::Reauth,
            ann,
            &serde_json::json!({ "n": 3 }),
        )
        .await
        .unwrap();
        let stale = store(
            &mut conn,
            CeremonyKind::Reauth,
            ann,
            &serde_json::json!({ "n": 4 }),
        )
        .await
        .unwrap();
        expire(&mut conn, &ended, "0 seconds").await;
        expire(&mut conn, &stale, "1 second").await;
        assert_eq!(
            take(&mut conn, &ended, CeremonyKind::Reauth).await.unwrap(),
            None
        );
        assert_eq!(
            take(&mut conn, &live, CeremonyKind::Reauth).await.unwrap(),
            None
        );
        let taken = take(&mut conn, &live, CeremonyKind::Register)
            .await
            .unwrap();
        assert_eq!(taken, Some((ann, serde_json::json!({ "n": 1 }))));
        assert_eq!(
            take(&mut conn, &live, CeremonyKind::Register)
                .await
                .unwrap(),
            None
        );
        let row: (Option<Uuid>, String, bool) = sqlx::query_as(
            "SELECT user_id, kind, expires_at BETWEEN now() + interval '299 seconds' \
             AND now() + interval '301 seconds' FROM webauthn_ceremonies WHERE token_hash = $1",
        )
        .bind(open.hash().as_slice())
        .fetch_one(&mut *conn)
        .await
        .unwrap();
        assert_eq!(row, (None, "authenticate".into(), true));
        drop(conn);
        prune(db).await.unwrap();
        let left: Vec<String> = sqlx::query_scalar("SELECT kind FROM webauthn_ceremonies")
            .fetch_all(db.pool())
            .await
            .unwrap();
        assert_eq!(left, ["authenticate"]);
        let mut conn = db.pool().acquire().await.unwrap();
        let taken = take(&mut conn, &open, CeremonyKind::Authenticate)
            .await
            .unwrap();
        assert_eq!(taken, Some((None, serde_json::json!({ "n": 2 }))));
        drop(conn);
        test.drop_db().await.unwrap();
    }

    #[test]
    fn ceremonies_last_five_minutes() {
        assert_eq!(CEREMONY_TTL.as_secs(), 300);
    }

    #[test]
    fn kinds_have_their_database_names() {
        assert_eq!(CeremonyKind::Register.as_str(), "register");
        assert_eq!(CeremonyKind::Authenticate.as_str(), "authenticate");
        assert_eq!(CeremonyKind::Reauth.as_str(), "reauth");
    }
}
