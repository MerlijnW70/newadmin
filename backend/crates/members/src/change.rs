use commands::{Command, CommandCtx};
use db::DbError;
use kernel::{AppError, AppResult, MembershipRole, Permission, TenantId, UserId};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::list::{Done, Member, find_member};
use crate::rules::{check_last_owner, check_owner_rule, parse_role};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeMemberRole {
    pub user_id: UserId,
    pub role: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveMember {
    pub user_id: UserId,
}

async fn lock_owners(conn: &mut PgConnection, tenant: TenantId) -> AppResult<usize> {
    let owners: Vec<Uuid> = sqlx::query_scalar(
        "SELECT user_id FROM memberships WHERE organization_id = $1 AND role = 'owner' \
         ORDER BY user_id FOR UPDATE",
    )
    .bind(tenant.as_uuid())
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    Ok(owners.len())
}

async fn lock_target(
    conn: &mut PgConnection,
    tenant: TenantId,
    user: UserId,
) -> AppResult<MembershipRole> {
    let role: Option<String> = sqlx::query_scalar(
        "SELECT role FROM memberships WHERE organization_id = $1 AND user_id = $2 FOR UPDATE",
    )
    .bind(tenant.as_uuid())
    .bind(user.as_uuid())
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    role.ok_or(AppError::NotFound)?.parse()
}

async fn lock(ctx: &mut CommandCtx<'_>, user: UserId) -> AppResult<(usize, MembershipRole)> {
    let tenant = ctx.tenant();
    let owners = lock_owners(ctx.conn(), tenant).await?;
    let current = lock_target(ctx.conn(), tenant, user).await?;
    Ok((owners, current))
}

impl Command for ChangeMemberRole {
    const NAME: &'static str = "members.change_role";
    const PERMISSION: Permission = Permission::MembersManage;
    type Output = Member;

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Member> {
        let new = parse_role(&self.role).map_err(|field| AppError::Validation {
            fields: vec![field],
        })?;
        let (owners, current) = lock(ctx, self.user_id).await?;
        check_owner_rule(ctx.role(), Some(current), Some(new))?;
        check_last_owner(current, Some(new), owners)?;
        let tenant = ctx.tenant();
        if current != new {
            sqlx::query(
                "UPDATE memberships SET role = $3 WHERE organization_id = $1 AND user_id = $2",
            )
            .bind(tenant.as_uuid())
            .bind(self.user_id.as_uuid())
            .bind(new.as_str())
            .execute(ctx.conn())
            .await
            .map_err(DbError::from)?;
        }
        find_member(ctx.conn(), tenant, self.user_id)
            .await?
            .ok_or(AppError::NotFound)
    }
}

impl Command for RemoveMember {
    const NAME: &'static str = "members.remove";
    const PERMISSION: Permission = Permission::MembersManage;
    type Output = Done;

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Done> {
        let (owners, current) = lock(ctx, self.user_id).await?;
        check_owner_rule(ctx.role(), Some(current), None)?;
        check_last_owner(current, None, owners)?;
        let tenant = ctx.tenant();
        sqlx::query("DELETE FROM memberships WHERE organization_id = $1 AND user_id = $2")
            .bind(tenant.as_uuid())
            .bind(self.user_id.as_uuid())
            .execute(ctx.conn())
            .await
            .map_err(DbError::from)?;
        Ok(Done {})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn command_metadata_is_fixed() {
        assert_eq!(ChangeMemberRole::NAME, "members.change_role");
        assert_eq!(ChangeMemberRole::PERMISSION, Permission::MembersManage);
        assert_eq!(RemoveMember::NAME, "members.remove");
        assert_eq!(RemoveMember::PERMISSION, Permission::MembersManage);
        let user = UserId::from_uuid(Uuid::from_u128(4));
        let change = ChangeMemberRole {
            user_id: user,
            role: "admin".into(),
        };
        let id = user.to_string();
        assert_eq!(
            change.audit_input(),
            json!({ "user_id": id, "role": "admin" })
        );
        let remove = RemoveMember { user_id: user };
        assert_eq!(remove.audit_input(), json!({ "user_id": id }));
    }
}
