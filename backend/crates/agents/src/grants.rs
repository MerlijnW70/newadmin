use std::collections::BTreeSet;

use commands::{Command, CommandCtx, after_state};
use db::{Db, DbError};
use kernel::Code;
use kernel::codes::SCOPES_INVALID;
use kernel::{AppError, AppResult, FieldError, Permission, TenantId, UserId, role_allows};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use sqlx::types::Uuid;
use tools::registry;
use utoipa::ToSchema;

use crate::codes::{EXPIRY_INVALID, NAME_INVALID, TOOL_UNKNOWN};
use crate::model::{
    AgentScope, GRANT_LIMIT, GrantKind, GrantView, MAX_ACTIVE_GRANTS, MAX_EXPIRY_DAYS,
    MAX_NAME_CHARS, MIN_EXPIRY_DAYS, Viewer, stored_scopes,
};
use crate::token::AgentToken;

const GRANT_COLUMNS: &str = "id, kind, name, scopes, tool_allowlist, user_id, \
     to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), \
     to_char(expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), \
     to_char(revoked_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), \
     to_char(last_used_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')";

type GrantRow = (
    Uuid,
    String,
    String,
    Vec<String>,
    Option<Vec<String>>,
    Uuid,
    String,
    String,
    Option<String>,
    Option<String>,
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreateGrant {
    pub name: String,
    pub scopes: Vec<String>,
    pub tool_allowlist: Option<Vec<String>>,
    pub expires_in_days: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedGrant {
    pub grant: GrantView,
    pub token: AgentToken,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateOauthGrant {
    pub client_id: String,
    pub name: String,
    pub scopes: Vec<AgentScope>,
    pub tool_allowlist: Option<Vec<String>>,
    pub resource: String,
    pub expires_in_days: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokeGrant {
    pub grant_id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidGrant {
    pub name: String,
    pub scopes: Vec<AgentScope>,
    pub tool_allowlist: Option<Vec<String>>,
    pub expires_in_days: i32,
}

fn field(field: &str, code: Code, message: &str) -> FieldError {
    FieldError {
        field: field.into(),
        code,
        detail: None,
        message: message.into(),
    }
}

fn valid_name(name: &str) -> Option<String> {
    let name = name.trim();
    let count = name.chars().count();
    (1..=MAX_NAME_CHARS)
        .contains(&count)
        .then(|| name.to_string())
}

fn valid_scopes(texts: &[String]) -> Option<Vec<AgentScope>> {
    let scopes = texts
        .iter()
        .map(String::as_str)
        .map(AgentScope::parse)
        .collect::<Option<BTreeSet<AgentScope>>>()?;
    (!scopes.is_empty()).then(|| scopes.into_iter().collect())
}

fn valid_allowlist(names: &Option<Vec<String>>) -> Option<Option<Vec<String>>> {
    let Some(names) = names else {
        return Some(None);
    };
    let known = names
        .iter()
        .all(|name| registry().iter().any(|spec| spec.name == name));
    let unique: BTreeSet<String> = names.iter().cloned().collect();
    known.then(|| Some(unique.into_iter().collect()))
}

pub fn validate(input: &CreateGrant) -> AppResult<ValidGrant> {
    let name = valid_name(&input.name);
    let scopes = valid_scopes(&input.scopes);
    let allowlist = valid_allowlist(&input.tool_allowlist);
    let days = i32::try_from(input.expires_in_days)
        .ok()
        .filter(|days| (MIN_EXPIRY_DAYS..=MAX_EXPIRY_DAYS).contains(days));
    let mut fields = Vec::new();
    if name.is_none() {
        fields.push(field(
            "name",
            NAME_INVALID,
            "Name must be 1 to 60 characters",
        ));
    }
    if scopes.is_none() {
        let message = "Scopes must be a non-empty list of tools:read and tools:propose";
        fields.push(field("scopes", SCOPES_INVALID, message));
    }
    if allowlist.is_none() {
        let message = "Every tool in the allowlist must be a known tool";
        fields.push(field("tool_allowlist", TOOL_UNKNOWN, message));
    }
    if days.is_none() {
        let message = "The grant must expire in 1 to 90 days";
        fields.push(field("expires_in_days", EXPIRY_INVALID, message));
    }
    match (name, scopes, allowlist, days) {
        (Some(name), Some(scopes), Some(tool_allowlist), Some(expires_in_days)) => Ok(ValidGrant {
            name,
            scopes,
            tool_allowlist,
            expires_in_days,
        }),
        _ => Err(AppError::Validation { fields }),
    }
}

fn view(row: GrantRow) -> AppResult<GrantView> {
    let (id, kind, name, scopes, tool_allowlist, user, created, expires, revoked, used) = row;
    Ok(GrantView {
        id,
        kind: GrantKind::parse(&kind)?,
        name,
        scopes: stored_scopes(&scopes)?,
        tool_allowlist,
        user_id: UserId::from_uuid(user),
        created_at: created,
        expires_at: expires,
        revoked_at: revoked,
        last_used_at: used,
    })
}

async fn lock_member(conn: &mut PgConnection, tenant: TenantId, user: UserId) -> AppResult<()> {
    let found: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM memberships WHERE organization_id = $1 AND user_id = $2 FOR UPDATE",
    )
    .bind(tenant.as_uuid())
    .bind(user.as_uuid())
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    found.map(|_| ()).ok_or(AppError::Forbidden)
}

async fn active_grants(conn: &mut PgConnection, tenant: TenantId, user: UserId) -> AppResult<i64> {
    let count = sqlx::query_scalar(
        "SELECT count(*) FROM agent_grants WHERE tenant_id = $1 AND user_id = $2 \
         AND revoked_at IS NULL AND expires_at > now()",
    )
    .bind(tenant.as_uuid())
    .bind(user.as_uuid())
    .fetch_one(conn)
    .await
    .map_err(DbError::from)?;
    Ok(count)
}

pub fn check_limit(active: i64) -> AppResult<()> {
    if active >= MAX_ACTIVE_GRANTS {
        return Err(AppError::Conflict {
            code: GRANT_LIMIT,
            message: "You already have 25 active agent grants in this organization".into(),
        });
    }
    Ok(())
}

struct Audience<'a> {
    client_id: &'a str,
    resource: &'a str,
}

async fn insert_grant(
    conn: &mut PgConnection,
    (tenant, user): (TenantId, UserId),
    grant: &ValidGrant,
    audience: Option<Audience<'_>>,
) -> AppResult<GrantView> {
    let scopes: Vec<&str> = grant.scopes.iter().map(AgentScope::as_str).collect();
    let kind = match audience {
        Some(_) => GrantKind::Oauth,
        None => GrantKind::Personal,
    };
    let sql = format!(
        "INSERT INTO agent_grants (tenant_id, user_id, kind, name, scopes, tool_allowlist, \
         expires_at, client_id, resource) \
         VALUES ($1, $2, $3, $4, $5, $6, now() + make_interval(days => $7), $8, $9) \
         RETURNING {GRANT_COLUMNS}"
    );
    let row: GrantRow = sqlx::query_as(&sql)
        .bind(tenant.as_uuid())
        .bind(user.as_uuid())
        .bind(kind.as_str())
        .bind(&grant.name)
        .bind(&scopes)
        .bind(&grant.tool_allowlist)
        .bind(grant.expires_in_days)
        .bind(audience.as_ref().map(|audience| audience.client_id))
        .bind(audience.as_ref().map(|audience| audience.resource))
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    view(row)
}

async fn insert_token(conn: &mut PgConnection, grant: Uuid, token: &AgentToken) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO agent_tokens (token_hash, grant_id, kind, expires_at) \
         SELECT $1, id, 'access', expires_at FROM agent_grants WHERE id = $2",
    )
    .bind(token.hash().as_slice())
    .bind(grant)
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

impl Command for CreateGrant {
    const NAME: &'static str = "agents.create_grant";
    const PERMISSION: Permission = Permission::AccountSelf;
    type Output = CreatedGrant;

    fn audit_output(output: &CreatedGrant) -> Option<Value> {
        after_state(&output.grant)
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<CreatedGrant> {
        let grant = validate(&self)?;
        let (tenant, user) = (ctx.tenant(), ctx.actor().user_id);
        lock_member(ctx.conn(), tenant, user).await?;
        check_limit(active_grants(ctx.conn(), tenant, user).await?)?;
        let grant = insert_grant(ctx.conn(), (tenant, user), &grant, None).await?;
        let token = AgentToken::generate();
        insert_token(ctx.conn(), grant.id, &token).await?;
        Ok(CreatedGrant { grant, token })
    }
}

pub fn validate_oauth(input: &CreateOauthGrant) -> AppResult<ValidGrant> {
    let mut fields = Vec::new();
    let allowlist = valid_allowlist(&input.tool_allowlist);
    if input.scopes.is_empty() {
        let message = "Scopes must be a non-empty list of tools:read and tools:propose";
        fields.push(field("scopes", SCOPES_INVALID, message));
    }
    if allowlist.is_none() {
        let message = "Every tool in the allowlist must be a known tool";
        fields.push(field("tool_allowlist", TOOL_UNKNOWN, message));
    }
    match allowlist {
        Some(tool_allowlist) if fields.is_empty() => Ok(ValidGrant {
            name: input.name.clone(),
            scopes: input
                .scopes
                .iter()
                .copied()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
            tool_allowlist,
            expires_in_days: input.expires_in_days,
        }),
        _ => Err(AppError::Validation { fields }),
    }
}

impl Command for CreateOauthGrant {
    const NAME: &'static str = "agents.create_grant";
    const PERMISSION: Permission = Permission::AccountSelf;
    type Output = GrantView;

    fn audit_output(output: &GrantView) -> Option<Value> {
        after_state(output)
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<GrantView> {
        let grant = validate_oauth(&self)?;
        let (tenant, user) = (ctx.tenant(), ctx.actor().user_id);
        lock_member(ctx.conn(), tenant, user).await?;
        check_limit(active_grants(ctx.conn(), tenant, user).await?)?;
        let audience = Audience {
            client_id: &self.client_id,
            resource: &self.resource,
        };
        insert_grant(ctx.conn(), (tenant, user), &grant, Some(audience)).await
    }
}

pub fn may_revoke(viewer: Viewer, owner: UserId) -> bool {
    owner == viewer.user || role_allows(viewer.role, Permission::OrgManage)
}

impl Command for RevokeGrant {
    const NAME: &'static str = "agents.revoke_grant";
    const PERMISSION: Permission = Permission::AccountSelf;
    type Output = GrantView;

    fn audit_output(output: &GrantView) -> Option<Value> {
        after_state(output)
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<GrantView> {
        let tenant = ctx.tenant();
        let viewer = Viewer {
            user: ctx.actor().user_id,
            role: ctx.role(),
        };
        let owner: Option<Uuid> = sqlx::query_scalar(
            "SELECT user_id FROM agent_grants WHERE id = $1 AND tenant_id = $2 FOR UPDATE",
        )
        .bind(self.grant_id)
        .bind(tenant.as_uuid())
        .fetch_optional(ctx.conn())
        .await
        .map_err(DbError::from)?;
        let owner = owner.map(UserId::from_uuid).ok_or(AppError::NotFound)?;
        if !may_revoke(viewer, owner) {
            return Err(AppError::NotFound);
        }
        sqlx::query(
            "UPDATE agent_tokens SET revoked_at = coalesce(revoked_at, now()) WHERE grant_id = $1",
        )
        .bind(self.grant_id)
        .execute(ctx.conn())
        .await
        .map_err(DbError::from)?;
        let sql = format!(
            "UPDATE agent_grants SET revoked_at = coalesce(revoked_at, now()) WHERE id = $1 \
             RETURNING {GRANT_COLUMNS}"
        );
        let row: GrantRow = sqlx::query_as(&sql)
            .bind(self.grant_id)
            .fetch_one(ctx.conn())
            .await
            .map_err(DbError::from)?;
        view(row)
    }
}

pub async fn list_grants(db: &Db, tenant: TenantId, viewer: Viewer) -> AppResult<Vec<GrantView>> {
    let only = (!role_allows(viewer.role, Permission::OrgManage)).then(|| viewer.user.as_uuid());
    let sql = format!(
        "SELECT {GRANT_COLUMNS} FROM agent_grants WHERE tenant_id = $1 \
         AND ($2::uuid IS NULL OR user_id = $2) ORDER BY created_at DESC, id DESC"
    );
    let mut tx = db.tenant_tx(tenant).await?;
    let rows: Vec<GrantRow> = sqlx::query_as(&sql)
        .bind(tenant.as_uuid())
        .bind(only)
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    rows.into_iter().map(view).collect()
}

#[cfg(test)]
mod tests {
    use kernel::MembershipRole as R;

    use super::*;

    #[test]
    fn may_revoke_needs_ownership_or_org_manage() {
        let (me, you) = (
            UserId::from_uuid(Uuid::from_u128(1)),
            UserId::from_uuid(Uuid::from_u128(2)),
        );
        for role in [R::Owner, R::Admin, R::Member, R::Bookkeeper, R::ReadOnly] {
            let viewer = Viewer { user: me, role };
            assert!(may_revoke(viewer, me), "{role:?}");
            let manager = matches!(role, R::Owner | R::Admin);
            assert_eq!(may_revoke(viewer, you), manager, "{role:?}");
        }
    }

    #[test]
    fn oauth_grants_need_scopes_and_known_tools() {
        let input = CreateOauthGrant {
            client_id: "fictional-client".into(),
            name: "Fictional Desktop".into(),
            scopes: vec![AgentScope::Propose, AgentScope::Read, AgentScope::Propose],
            tool_allowlist: Some(vec!["clients.list".into(), "clients.list".into()]),
            resource: "https://app.example.com/mcp".into(),
            expires_in_days: 90,
        };
        let expected = ValidGrant {
            name: "Fictional Desktop".into(),
            scopes: vec![AgentScope::Read, AgentScope::Propose],
            tool_allowlist: Some(vec!["clients.list".into()]),
            expires_in_days: 90,
        };
        assert_eq!(validate_oauth(&input), Ok(expected));
        let empty = CreateOauthGrant {
            scopes: Vec::new(),
            tool_allowlist: Some(vec!["clients.drop".into()]),
            ..input.clone()
        };
        let Err(AppError::Validation { fields }) = validate_oauth(&empty) else {
            unreachable!("expected a validation error");
        };
        let codes: Vec<&str> = fields.iter().map(|field| field.code.as_str()).collect();
        assert_eq!(codes, ["scopes_invalid", "tool_unknown"]);
        let no_scopes = CreateOauthGrant {
            scopes: Vec::new(),
            ..input.clone()
        };
        assert!(validate_oauth(&no_scopes).is_err());
        let open = CreateOauthGrant {
            tool_allowlist: None,
            ..input
        };
        assert_eq!(
            validate_oauth(&open).map(|grant| grant.tool_allowlist),
            Ok(None)
        );
        assert_eq!(CreateOauthGrant::NAME, "agents.create_grant");
    }

    #[test]
    fn the_limit_is_twenty_five_active_grants() {
        assert_eq!(check_limit(0), Ok(()));
        assert_eq!(check_limit(24), Ok(()));
        let conflict = AppError::Conflict {
            code: GRANT_LIMIT,
            message: "You already have 25 active agent grants in this organization".into(),
        };
        assert_eq!(check_limit(25), Err(conflict.clone()));
        assert_eq!(check_limit(26), Err(conflict));
    }
}
