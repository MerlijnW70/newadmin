use commands::{AuditRecord, AuditTrail, Batch, Outcome, record_with};
use db::{Db, DbError};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole, TenantId, UserId};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use tools::dispatch_in;

use crate::commands::{refusal, refuse};
use crate::model::{AUTO_APPROVED, HUMAN_APPROVED, PENDING, Proposal};
use crate::query::load;
use crate::refs::resolve;

pub const APPLY_PROPOSAL: &str = "ai.apply_proposal";
pub const MAX_ERROR_CHARS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Approval {
    Human,
    Auto {
        policy_version: i32,
        acknowledge: bool,
    },
}

type Decided = (&'static str, Option<Uuid>, Option<i32>, bool);

impl Approval {
    pub fn actor(self, user: UserId) -> Actor {
        let kind = match self {
            Approval::Human => ActorKind::Human,
            Approval::Auto { .. } => ActorKind::Ai,
        };
        Actor {
            user_id: user,
            kind,
        }
    }

    pub fn audit_input(self, id: Uuid, expected_version: i32, steps: usize) -> Value {
        let mut input = json!({ "id": id, "expected_version": expected_version, "steps": steps });
        if let Approval::Auto { policy_version, .. } = self
            && let Some(object) = input.as_object_mut()
        {
            object.insert("approval".to_string(), json!(AUTO_APPROVED));
            object.insert("policy_version".to_string(), json!(policy_version));
        }
        input
    }

    pub fn decided(self, user: UserId) -> Decided {
        match self {
            Approval::Human => (HUMAN_APPROVED, Some(user.as_uuid()), None, true),
            Approval::Auto {
                policy_version,
                acknowledge,
            } => (AUTO_APPROVED, None, Some(policy_version), acknowledge),
        }
    }
}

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

pub fn public_message(error: &AppError) -> String {
    match error {
        AppError::BadRequest { message, .. }
        | AppError::Conflict { message, .. }
        | AppError::Unprocessable { message, .. } => message.clone(),
        AppError::Validation { .. } => "Validation failed".into(),
        AppError::Unauthorized | AppError::Unauthenticated { .. } => {
            "Authentication required".into()
        }
        AppError::Forbidden | AppError::Denied { .. } => "Access denied".into(),
        AppError::NotFound => "Resource not found".into(),
        AppError::Gone { .. } => "Resource is gone".into(),
        AppError::PayloadTooLarge => "Request body too large".into(),
        AppError::UnsupportedMediaType | AppError::Unsupported { .. } => {
            "Unsupported media type".into()
        }
        AppError::RateLimited | AppError::LimitReached { .. } => "Too many requests".into(),
        AppError::Timeout => "Request timed out".into(),
        AppError::Unavailable | AppError::ServiceUnavailable { .. } => "Service unavailable".into(),
        AppError::Internal(_) => "Internal server error".into(),
    }
}

pub fn logged_message(error: &AppError) -> String {
    if let AppError::Internal(detail) = error {
        tracing::error!(error = %detail, "internal error hidden from the caller");
    }
    public_message(error)
}

pub fn error_message(error: &AppError) -> String {
    logged_message(error)
        .chars()
        .take(MAX_ERROR_CHARS)
        .collect()
}

fn proposal_trail(id: Uuid) -> AuditTrail {
    AuditTrail {
        proposal_id: Some(id),
        ..AuditTrail::default()
    }
}

async fn lock(
    conn: &mut PgConnection,
    id: Uuid,
    expected: i32,
) -> AppResult<(Vec<Step>, Option<String>, String)> {
    let stored: Option<(i32, String, Option<String>, String)> = sqlx::query_as(
        "SELECT version, status, model, origin FROM ai_proposals WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::from)?;
    let Some((version, status, model, origin)) = stored else {
        return Err(refusal(None, expected));
    };
    if let Some(error) = locked_refusal(Some((version, status)), expected) {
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
    let steps = rows
        .into_iter()
        .map(|(position, tool, input)| {
            let input =
                serde_json::from_str(&input).map_err(|e| AppError::Internal(e.to_string()))?;
            Ok(Step {
                position,
                tool,
                input,
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
    Ok((steps, model, origin))
}

async fn finish(
    batch: &mut Batch<'_>,
    tenant: TenantId,
    (user, approval): (UserId, Approval),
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
    let (approval_code, decided_by, policy_version, acknowledged) = approval.decided(user);
    sqlx::query(
        "UPDATE ai_proposals SET status = 'applied', approval = $2, decided_by = $3, \
         decided_at = now(), policy_version = $4, \
         acknowledged_at = CASE WHEN $5 THEN now() END, acknowledged_by = $3, \
         version = version + 1, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(approval_code)
    .bind(decided_by)
    .bind(policy_version)
    .bind(acknowledged)
    .execute(batch.conn())
    .await
    .map_err(DbError::from)?;
    let entry = AuditRecord {
        tenant,
        actor: approval.actor(user),
        command: APPLY_PROPOSAL,
        outcome: Outcome::Ok,
        error_code: None,
        input: audit_input,
    };
    record_with(batch.conn(), &entry, &proposal_trail(id)).await?;
    Ok(())
}

async fn mark_failed(
    db: &Db,
    tenant: TenantId,
    actor: Actor,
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
    .bind(error.code().as_str())
    .bind(error_message(error))
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?;
    if row.is_none() {
        return Err(refuse(tx.conn(), id, expected).await);
    }
    let entry = AuditRecord {
        tenant,
        actor,
        command: APPLY_PROPOSAL,
        outcome: Outcome::Error,
        error_code: Some(error.code().as_str()),
        input: audit_input,
    };
    record_with(tx.conn(), &entry, &proposal_trail(id)).await?;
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
    let target = (id, expected_version);
    apply_as(db, (user, Approval::Human), tenant, role, target).await
}

pub(crate) async fn apply_as(
    db: &Db,
    (user, approval): (UserId, Approval),
    tenant: TenantId,
    role: MembershipRole,
    (id, expected_version): (Uuid, i32),
) -> AppResult<Proposal> {
    let ai = Actor {
        user_id: user,
        kind: ActorKind::Ai,
    };
    let mut batch = Batch::begin(db, ai, tenant, role).await?;
    let (steps, model, origin) = lock(batch.conn(), id, expected_version).await?;
    let mut batch = batch.with_trail(id, model).with_origin(origin);
    let audit_input = approval.audit_input(id, expected_version, steps.len());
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
                    approval.actor(user),
                    (id, expected_version),
                    &audit_input,
                    failed,
                )
                .await;
            }
        }
    }
    let approver = (user, approval);
    finish(&mut batch, tenant, approver, id, &audit_input, &outputs).await?;
    batch.commit().await?;
    let mut tx = db.tenant_tx(tenant).await?;
    let proposal = load(tx.conn(), id).await?;
    tx.commit().await?;
    Ok(proposal)
}
