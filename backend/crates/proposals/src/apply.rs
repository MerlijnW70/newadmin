use commands::{AuditRecord, Batch, Outcome, record};
use db::{Db, DbError};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole, TenantId, UserId};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use tools::dispatch_in;

use crate::commands::{refusal, refuse};
use crate::model::{PENDING, Proposal};
use crate::query::load;
use crate::refs::resolve;

pub const APPLY_PROPOSAL: &str = "ai.apply_proposal";
pub const MAX_ERROR_CHARS: usize = 500;

struct Step {
    position: i32,
    tool: String,
    input: Value,
}

pub fn locked_refusal(stored: Option<(i32, String)>, expected: i32) -> Option<AppError> {
    match stored {
        Some((version, status)) if version == expected && status == PENDING => None,
        Some((version, _)) => Some(refusal(Some(version), expected)),
        None => Some(refusal(None, expected)),
    }
}

pub fn error_message(error: &AppError) -> String {
    error.to_string().chars().take(MAX_ERROR_CHARS).collect()
}

async fn lock(conn: &mut PgConnection, id: Uuid, expected: i32) -> AppResult<Vec<Step>> {
    let stored =
        sqlx::query_as("SELECT version, status FROM ai_proposals WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(DbError::from)?;
    if let Some(error) = locked_refusal(stored, expected) {
        return Err(error);
    }
    let rows: Vec<(i32, String, String)> = sqlx::query_as(
        "SELECT position, tool, input::text FROM ai_proposal_steps \
         WHERE proposal_id = $1 ORDER BY position",
    )
    .bind(id)
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    rows.into_iter()
        .map(|(position, tool, input)| {
            let input =
                serde_json::from_str(&input).map_err(|e| AppError::Internal(e.to_string()))?;
            Ok(Step {
                position,
                tool,
                input,
            })
        })
        .collect()
}

fn human(user: UserId) -> Actor {
    Actor {
        user_id: user,
        kind: ActorKind::Human,
    }
}

async fn finish(
    batch: &mut Batch<'_>,
    tenant: TenantId,
    user: UserId,
    id: Uuid,
    audit_input: &Value,
    outputs: &[(i32, Value)],
) -> AppResult<()> {
    for (position, output) in outputs {
        sqlx::query(
            "UPDATE ai_proposal_steps SET output = $3::jsonb \
             WHERE proposal_id = $1 AND position = $2",
        )
        .bind(id)
        .bind(position)
        .bind(output.to_string())
        .execute(batch.conn())
        .await
        .map_err(DbError::from)?;
    }
    sqlx::query(
        "UPDATE ai_proposals SET status = 'applied', decided_by = $2, decided_at = now(), \
         version = version + 1, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(user.as_uuid())
    .execute(batch.conn())
    .await
    .map_err(DbError::from)?;
    let entry = AuditRecord {
        tenant,
        actor: human(user),
        command: APPLY_PROPOSAL,
        outcome: Outcome::Ok,
        error_code: None,
        input: audit_input,
    };
    record(batch.conn(), &entry).await?;
    Ok(())
}

async fn mark_failed(
    db: &Db,
    tenant: TenantId,
    user: UserId,
    (id, expected): (Uuid, i32),
    audit_input: &Value,
    (position, error): (i32, &AppError),
) -> AppResult<Proposal> {
    let mut tx = db.tenant_tx(tenant).await?;
    let row: Option<Uuid> = sqlx::query_scalar(
        "UPDATE ai_proposals SET status = 'failed', failed_step = $3, error_code = $4, \
         error_message = $5, version = version + 1, updated_at = now() \
         WHERE id = $1 AND version = $2 AND status = 'pending' RETURNING id",
    )
    .bind(id)
    .bind(expected)
    .bind(position)
    .bind(error.code())
    .bind(error_message(error))
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?;
    if row.is_none() {
        return Err(refuse(tx.conn(), id, expected).await);
    }
    let entry = AuditRecord {
        tenant,
        actor: human(user),
        command: APPLY_PROPOSAL,
        outcome: Outcome::Error,
        error_code: Some(error.code()),
        input: audit_input,
    };
    record(tx.conn(), &entry).await?;
    let proposal = load(tx.conn(), id).await?;
    tx.commit().await?;
    Ok(proposal)
}

pub async fn apply_proposal(
    db: &Db,
    user: UserId,
    tenant: TenantId,
    role: MembershipRole,
    id: Uuid,
    expected_version: i32,
) -> AppResult<Proposal> {
    let ai = Actor {
        user_id: user,
        kind: ActorKind::Ai,
    };
    let mut batch = Batch::begin(db, ai, tenant, role).await?;
    let steps = lock(batch.conn(), id, expected_version).await?;
    let audit_input =
        json!({ "id": id, "expected_version": expected_version, "steps": steps.len() });
    let mut outputs: Vec<(i32, Value)> = Vec::new();
    for step in steps {
        let earlier: Vec<Value> = outputs.iter().map(|(_, output)| output.clone()).collect();
        let (input, result) = match resolve(&step.input, &earlier) {
            Ok(input) => {
                let result = dispatch_in(&mut batch, &step.tool, input.clone()).await;
                (input, result)
            }
            Err(error) => (step.input, Err(error)),
        };
        match result {
            Ok(output) => outputs.push((step.position, output)),
            Err(error) => {
                batch.fail(&step.tool, &input, &error).await;
                let failed = (step.position, &error);
                return mark_failed(
                    db,
                    tenant,
                    user,
                    (id, expected_version),
                    &audit_input,
                    failed,
                )
                .await;
            }
        }
    }
    finish(&mut batch, tenant, user, id, &audit_input, &outputs).await?;
    batch.commit().await?;
    let mut tx = db.tenant_tx(tenant).await?;
    let proposal = load(tx.conn(), id).await?;
    tx.commit().await?;
    Ok(proposal)
}
