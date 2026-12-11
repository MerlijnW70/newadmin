use db::{Db, DbError};
use kernel::{Actor, AppError, AppResult, TenantId, UserId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

pub const MIN_LIMIT: i64 = 1;
pub const MAX_LIMIT: i64 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    Denied,
    Error,
}

impl Outcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            Outcome::Ok => "ok",
            Outcome::Denied => "denied",
            Outcome::Error => "error",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubjectType {
    Client,
    Document,
    Payment,
    Proposal,
    BankStatement,
    BankTransaction,
}

pub const SUBJECT_TYPES: [SubjectType; 6] = [
    SubjectType::Client,
    SubjectType::Document,
    SubjectType::Payment,
    SubjectType::Proposal,
    SubjectType::BankStatement,
    SubjectType::BankTransaction,
];

impl SubjectType {
    pub fn as_str(&self) -> &'static str {
        match self {
            SubjectType::Client => "client",
            SubjectType::Document => "document",
            SubjectType::Payment => "payment",
            SubjectType::Proposal => "proposal",
            SubjectType::BankStatement => "bank_statement",
            SubjectType::BankTransaction => "bank_transaction",
        }
    }

    pub fn parse(text: &str) -> Option<SubjectType> {
        SUBJECT_TYPES
            .into_iter()
            .find(|subject| subject.as_str() == text)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditTrail {
    pub subject: Option<(SubjectType, Uuid)>,
    pub proposal_id: Option<Uuid>,
    pub ai_model: Option<String>,
    pub agent_grant: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditRecord<'a> {
    pub tenant: TenantId,
    pub actor: Actor,
    pub command: &'a str,
    pub outcome: Outcome,
    pub error_code: Option<&'a str>,
    pub input: &'a Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct AuditEntry {
    pub id: i64,
    pub actor_user_id: Option<UserId>,
    pub actor_kind: String,
    pub command: String,
    pub outcome: String,
    pub error_code: Option<String>,
    #[schema(value_type = Object)]
    pub input: Value,
    #[schema(format = DateTime)]
    pub created_at: String,
}

pub(crate) type AuditRow = (
    i64,
    Option<Uuid>,
    String,
    String,
    String,
    Option<String>,
    String,
    String,
);

pub async fn record(conn: &mut PgConnection, entry: &AuditRecord<'_>) -> Result<(), DbError> {
    record_with(conn, entry, &AuditTrail::default()).await?;
    Ok(())
}

pub async fn record_with(
    conn: &mut PgConnection,
    entry: &AuditRecord<'_>,
    trail: &AuditTrail,
) -> Result<i64, DbError> {
    let id = sqlx::query_scalar(
        "INSERT INTO audit_log \
         (organization_id, actor_user_id, actor_kind, command, outcome, error_code, input, \
         subject_type, subject_id, proposal_id, ai_model, agent_grant_id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7::jsonb, $8, $9, $10, $11, $12) RETURNING id",
    )
    .bind(entry.tenant.as_uuid())
    .bind(entry.actor.user_id.as_uuid())
    .bind(entry.actor.kind.as_str())
    .bind(entry.command)
    .bind(entry.outcome.as_str())
    .bind(entry.error_code)
    .bind(entry.input.to_string())
    .bind(trail.subject.map(|(subject, _)| subject.as_str()))
    .bind(trail.subject.map(|(_, id)| id))
    .bind(trail.proposal_id)
    .bind(trail.ai_model.as_deref())
    .bind(trail.agent_grant)
    .fetch_one(conn)
    .await?;
    Ok(id)
}

pub fn clamp_limit(limit: i64) -> i64 {
    limit.clamp(MIN_LIMIT, MAX_LIMIT)
}

pub(crate) fn entry(row: AuditRow) -> AppResult<AuditEntry> {
    let (id, actor, actor_kind, command, outcome, error_code, input, created_at) = row;
    let input = serde_json::from_str(&input).map_err(|e| AppError::Internal(e.to_string()))?;
    Ok(AuditEntry {
        id,
        actor_user_id: actor.map(UserId::from_uuid),
        actor_kind,
        command,
        outcome,
        error_code,
        input,
        created_at,
    })
}

pub async fn list_recent(db: &Db, tenant: TenantId, limit: i64) -> AppResult<Vec<AuditEntry>> {
    let mut tx = db.tenant_tx(tenant).await?;
    let rows: Vec<AuditRow> = sqlx::query_as(
        "SELECT id, actor_user_id, actor_kind, command, outcome, error_code, input::text, \
         to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') \
         FROM audit_log ORDER BY created_at DESC, id DESC LIMIT $1",
    )
    .bind(clamp_limit(limit))
    .fetch_all(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    rows.into_iter().map(entry).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcomes_have_their_strings() {
        assert_eq!(Outcome::Ok.as_str(), "ok");
        assert_eq!(Outcome::Denied.as_str(), "denied");
        assert_eq!(Outcome::Error.as_str(), "error");
    }

    #[test]
    fn subject_types_have_their_strings_and_parse_back() {
        let names: Vec<&str> = SUBJECT_TYPES.iter().map(SubjectType::as_str).collect();
        assert_eq!(
            names,
            [
                "client",
                "document",
                "payment",
                "proposal",
                "bank_statement",
                "bank_transaction"
            ]
        );
        for subject in SUBJECT_TYPES {
            assert_eq!(SubjectType::parse(subject.as_str()), Some(subject));
            let json = serde_json::to_value(subject).unwrap();
            assert_eq!(json, serde_json::json!(subject.as_str()));
        }
        assert_eq!(SubjectType::parse("invoice"), None);
        assert_eq!(SubjectType::parse("Client"), None);
        assert_eq!(SubjectType::parse(""), None);
    }

    #[test]
    fn limits_are_clamped_to_one_through_two_hundred() {
        let cases = [
            (i64::MIN, 1),
            (-5, 1),
            (0, 1),
            (1, 1),
            (2, 2),
            (50, 50),
            (199, 199),
            (200, 200),
            (201, 200),
            (1000, 200),
            (i64::MAX, 200),
        ];
        for (limit, clamped) in cases {
            assert_eq!(clamp_limit(limit), clamped, "{limit}");
        }
    }

    #[test]
    fn rows_become_entries_with_parsed_input() {
        let user = Uuid::from_u128(7);
        let row = (
            3,
            Some(user),
            "ai".to_string(),
            "org.rename".to_string(),
            "error".to_string(),
            Some("conflict".to_string()),
            "{\"name\":\"X\"}".to_string(),
            "2026-01-02T03:04:05.000006Z".to_string(),
        );
        let expected = AuditEntry {
            id: 3,
            actor_user_id: Some(UserId::from_uuid(user)),
            actor_kind: "ai".into(),
            command: "org.rename".into(),
            outcome: "error".into(),
            error_code: Some("conflict".into()),
            input: serde_json::json!({ "name": "X" }),
            created_at: "2026-01-02T03:04:05.000006Z".into(),
        };
        assert_eq!(entry(row), Ok(expected));
    }

    #[test]
    fn unparseable_input_is_an_internal_error() {
        let row = (
            1,
            None,
            "human".to_string(),
            "c".to_string(),
            "ok".to_string(),
            None,
            "not json".to_string(),
            "t".to_string(),
        );
        assert!(matches!(entry(row), Err(AppError::Internal(_))));
    }
}
