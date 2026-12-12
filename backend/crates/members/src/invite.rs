use auth::Token;
use auth::signup::normalize_email;
use commands::{Command, CommandCtx};
use db::DbError;
use kernel::codes::INVALID_EMAIL;
use kernel::{AppError, AppResult, FieldError, MembershipRole, Permission, TenantId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::codes::{ALREADY_MEMBER, INVITE_PENDING};
use crate::list::{Done, INVITATION_COLUMNS, Invitation, InvitationRow, PENDING, invitation};
use crate::rules::{INVITATION_TTL_DAYS, check_owner_rule, parse_role};

pub const PENDING_INDEX: &str = "invitations_pending_email_idx";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct InviteMember {
    pub email: String,
    pub role: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Invited {
    pub invitation: Invitation,
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokeInvitation {
    pub invitation_id: Uuid,
}

pub fn already_member() -> AppError {
    AppError::Conflict {
        code: ALREADY_MEMBER,
        message: "This person is already a member".into(),
    }
}

pub fn invite_pending() -> AppError {
    AppError::Conflict {
        code: INVITE_PENDING,
        message: "An invitation for this email is already pending".into(),
    }
}

fn validate(input: &InviteMember) -> AppResult<(String, MembershipRole)> {
    let email = normalize_email(&input.email);
    let role = parse_role(&input.role);
    let mut fields = Vec::new();
    if email.is_none() {
        fields.push(FieldError {
            field: "email".into(),
            code: INVALID_EMAIL,
            detail: None,
            message: "Email address is invalid".into(),
        });
    }
    if let Err(field) = &role {
        fields.push(field.clone());
    }
    match (email, role) {
        (Some(email), Ok(role)) => Ok((email, role)),
        _ => Err(AppError::Validation { fields }),
    }
}

async fn exists(
    conn: &mut PgConnection,
    sql: &str,
    tenant: TenantId,
    email: &str,
) -> AppResult<bool> {
    let found = sqlx::query_scalar(sql)
        .bind(tenant.as_uuid())
        .bind(email)
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    Ok(found)
}

async fn retire_expired(conn: &mut PgConnection, tenant: TenantId, email: &str) -> AppResult<()> {
    sqlx::query(
        "UPDATE invitations SET revoked_at = now() WHERE organization_id = $1 \
         AND email = $2::citext AND accepted_at IS NULL AND revoked_at IS NULL \
         AND expires_at <= now()",
    )
    .bind(tenant.as_uuid())
    .bind(email)
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

fn insert_error(error: sqlx::Error) -> AppError {
    let pending = error
        .as_database_error()
        .and_then(|e| e.constraint())
        .is_some_and(|name| name == PENDING_INDEX);
    if pending {
        return invite_pending();
    }
    DbError::from(error).into()
}

impl Command for InviteMember {
    const NAME: &'static str = "members.invite";
    const PERMISSION: Permission = Permission::MembersManage;
    type Output = Invited;

    fn audit_input(&self) -> Value {
        json!({ "email": self.email, "role": self.role })
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Invited> {
        let (email, role) = validate(&self)?;
        check_owner_rule(ctx.role(), None, Some(role))?;
        let tenant = ctx.tenant();
        let member_sql = "SELECT EXISTS (SELECT 1 FROM memberships m JOIN users u \
             ON u.id = m.user_id WHERE m.organization_id = $1 AND u.email = $2::citext)";
        if exists(ctx.conn(), member_sql, tenant, &email).await? {
            return Err(already_member());
        }
        retire_expired(ctx.conn(), tenant, &email).await?;
        let pending_sql = format!(
            "SELECT EXISTS (SELECT 1 FROM invitations WHERE organization_id = $1 \
             AND email = $2::citext AND {PENDING})"
        );
        if exists(ctx.conn(), &pending_sql, tenant, &email).await? {
            return Err(invite_pending());
        }
        let token = Token::generate();
        let sql = format!(
            "INSERT INTO invitations \
             (organization_id, email, role, token_hash, invited_by, expires_at) \
             VALUES ($1, $2, $3, $4, $5, now() + make_interval(days => $6)) \
             RETURNING {INVITATION_COLUMNS}"
        );
        let row: InvitationRow = sqlx::query_as(&sql)
            .bind(tenant.as_uuid())
            .bind(&email)
            .bind(role.as_str())
            .bind(token.hash().to_vec())
            .bind(ctx.actor().user_id.as_uuid())
            .bind(INVITATION_TTL_DAYS)
            .fetch_one(ctx.conn())
            .await
            .map_err(insert_error)?;
        Ok(Invited {
            invitation: invitation(row)?,
            token: token.encode(),
        })
    }
}

impl Command for RevokeInvitation {
    const NAME: &'static str = "members.revoke_invite";
    const PERMISSION: Permission = Permission::MembersManage;
    type Output = Done;

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Done> {
        let tenant = ctx.tenant();
        let sql = format!(
            "UPDATE invitations SET revoked_at = now() \
             WHERE id = $1 AND organization_id = $2 AND {PENDING}"
        );
        let done = sqlx::query(&sql)
            .bind(self.invitation_id)
            .bind(tenant.as_uuid())
            .execute(ctx.conn())
            .await
            .map_err(DbError::from)?;
        if done.rows_affected() == 0 {
            return Err(AppError::NotFound);
        }
        Ok(Done {})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failing(email: &str, role: &str) -> Vec<(String, &'static str)> {
        let input = InviteMember {
            email: email.into(),
            role: role.into(),
        };
        match validate(&input) {
            Err(AppError::Validation { fields }) => fields
                .into_iter()
                .map(|f| (f.field, f.code.as_str()))
                .collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn valid_input_is_normalized() {
        let input = InviteMember {
            email: " New@X.Test ".into(),
            role: "admin".into(),
        };
        assert_eq!(
            validate(&input),
            Ok(("new@x.test".into(), MembershipRole::Admin))
        );
    }

    #[test]
    fn both_field_errors_are_collected() {
        let email = ("email".to_string(), "invalid_email");
        let role = ("role".to_string(), "invalid_role");
        assert_eq!(failing("nope", "king"), vec![email.clone(), role.clone()]);
        assert_eq!(failing("nope", "member"), vec![email]);
        assert_eq!(failing("a@b.nl", "king"), vec![role]);
    }

    #[test]
    fn command_metadata_and_audit_input_are_fixed() {
        assert_eq!(InviteMember::NAME, "members.invite");
        assert_eq!(InviteMember::PERMISSION, Permission::MembersManage);
        assert_eq!(RevokeInvitation::NAME, "members.revoke_invite");
        assert_eq!(RevokeInvitation::PERMISSION, Permission::MembersManage);
        let input = InviteMember {
            email: "a@b.nl".into(),
            role: "member".into(),
        };
        assert_eq!(
            input.audit_input(),
            json!({ "email": "a@b.nl", "role": "member" })
        );
        let revoke = RevokeInvitation {
            invitation_id: Uuid::from_u128(3),
        };
        assert_eq!(
            revoke.audit_input(),
            json!({ "invitation_id": Uuid::from_u128(3).to_string() })
        );
    }

    #[test]
    fn conflicts_have_their_codes() {
        assert_eq!(already_member().code(), "already_member");
        assert_eq!(invite_pending().code(), "invite_pending");
        assert_eq!(already_member().status_code(), 409);
        assert_eq!(invite_pending().status_code(), 409);
    }

    #[test]
    fn other_insert_errors_keep_their_mapping() {
        assert_eq!(
            insert_error(sqlx::Error::PoolTimedOut),
            AppError::Unavailable
        );
    }
}
