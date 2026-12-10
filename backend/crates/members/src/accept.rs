use auth::Token;
use commands::{AuditRecord, Outcome, record};
use db::{Db, DbError};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole, TenantId, UserId};
use serde::Serialize;
use serde_json::json;
use sqlx::types::Uuid;

use crate::invite::already_member;
use crate::list::{PENDING, role_name};

pub const ACCEPT_COMMAND: &str = "members.accept";

pub const INVITE_EMAIL_MISMATCH: AppError = AppError::Denied {
    code: "invite_email_mismatch",
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Accepted {
    pub organization_id: TenantId,
    pub name: String,
    pub slug: String,
    #[serde(serialize_with = "role_name")]
    pub role: MembershipRole,
}

async fn record_acceptance(db: &Db, entry: &AuditRecord<'_>) -> AppResult<()> {
    let mut tx = db.tenant_tx(entry.tenant).await?;
    record(tx.conn(), entry).await?;
    tx.commit().await?;
    Ok(())
}

async fn audit(db: &Db, user: UserId, tenant: TenantId, invitation: Uuid) {
    let input = json!({ "invitation_id": invitation });
    let entry = AuditRecord {
        tenant,
        actor: Actor {
            user_id: user,
            kind: ActorKind::Human,
        },
        command: ACCEPT_COMMAND,
        outcome: Outcome::Ok,
        error_code: None,
        input: &input,
    };
    if let Err(failure) = record_acceptance(db, &entry).await {
        tracing::error!(command = ACCEPT_COMMAND, error = %failure, "audit write failed");
    }
}

pub async fn accept_invitation(db: &Db, user: UserId, token: &str) -> AppResult<Accepted> {
    let token = Token::decode(token).ok_or(AppError::NotFound)?;
    let mut tx = db.system_tx().await?;
    let sql = format!(
        "SELECT i.id, i.organization_id, i.role, i.email = u.email \
         FROM invitations i JOIN users u ON u.id = $2 \
         WHERE i.token_hash = $1 AND {PENDING} FOR UPDATE OF i"
    );
    let row: Option<(Uuid, Uuid, String, bool)> = sqlx::query_as(&sql)
        .bind(token.hash().to_vec())
        .bind(user.as_uuid())
        .fetch_optional(tx.conn())
        .await
        .map_err(DbError::from)?;
    let (invitation, organization, role, same_email) = row.ok_or(AppError::NotFound)?;
    if !same_email {
        return Err(INVITE_EMAIL_MISMATCH);
    }
    let role: MembershipRole = role.parse()?;
    let inserted = sqlx::query(
        "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, $3) \
         ON CONFLICT (organization_id, user_id) DO NOTHING",
    )
    .bind(organization)
    .bind(user.as_uuid())
    .bind(role.as_str())
    .execute(tx.conn())
    .await
    .map_err(DbError::from)?;
    if inserted.rows_affected() == 0 {
        return Err(already_member());
    }
    sqlx::query("UPDATE invitations SET accepted_at = now() WHERE id = $1")
        .bind(invitation)
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?;
    let (name, slug): (String, String) =
        sqlx::query_as("SELECT name, slug::text FROM organizations WHERE id = $1")
            .bind(organization)
            .fetch_one(tx.conn())
            .await
            .map_err(DbError::from)?;
    tx.commit().await?;
    let organization_id = TenantId::from_uuid(organization);
    audit(db, user, organization_id, invitation).await;
    Ok(Accepted {
        organization_id,
        name,
        slug,
        role,
    })
}
