use std::time::Duration;

use db::{Db, DbError};
use kernel::{Actor, ActorKind, AppResult, MembershipRole, TenantId, UserId, role_allows};
use sqlx::types::Uuid;
use tools::{Effect, ToolSpec, registry};

use crate::model::{AgentScope, stored_scopes, token_invalid};
use crate::token::AgentToken;

pub const LAST_USED_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentPrincipal {
    pub grant_id: Uuid,
    pub tenant: TenantId,
    pub user: UserId,
    pub role: MembershipRole,
    pub scopes: Vec<AgentScope>,
    pub allowlist: Option<Vec<String>>,
    pub name: String,
    pub expires_at: String,
}

pub fn scope_for(effect: Effect) -> AgentScope {
    match effect {
        Effect::Read => AgentScope::Read,
        Effect::Write => AgentScope::Propose,
    }
}

impl AgentPrincipal {
    pub fn actor(&self) -> Actor {
        Actor {
            user_id: self.user,
            kind: ActorKind::Agent,
        }
    }

    pub fn allows(&self, tool: &ToolSpec) -> bool {
        let listed = self
            .allowlist
            .as_ref()
            .is_none_or(|names| names.iter().any(|name| name == tool.name));
        role_allows(self.role, tool.permission)
            && self.scopes.contains(&scope_for(tool.effect))
            && listed
    }

    pub fn tools(&self) -> Vec<&'static ToolSpec> {
        registry().iter().filter(|tool| self.allows(tool)).collect()
    }
}

type PrincipalRow = (
    Uuid,
    Uuid,
    Uuid,
    String,
    Vec<String>,
    Option<Vec<String>>,
    String,
    String,
);

pub async fn resolve(db: &Db, token: &AgentToken) -> AppResult<AgentPrincipal> {
    resolve_at(db, token, None).await
}

pub async fn resolve_at(
    db: &Db,
    token: &AgentToken,
    resource: Option<&str>,
) -> AppResult<AgentPrincipal> {
    let mut tx = db.system_tx().await?;
    let row: Option<PrincipalRow> = sqlx::query_as(
        "SELECT g.id, g.tenant_id, g.user_id, m.role, g.scopes, g.tool_allowlist, g.name, \
                to_char(g.expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') \
         FROM agent_tokens t \
         JOIN agent_grants g ON g.id = t.grant_id \
         JOIN users u ON u.id = g.user_id \
         JOIN memberships m ON m.organization_id = g.tenant_id AND m.user_id = g.user_id \
         WHERE t.token_hash = $1 AND t.kind = 'access' \
           AND t.revoked_at IS NULL AND t.expires_at > now() \
           AND g.revoked_at IS NULL AND g.expires_at > now() \
           AND u.disabled_at IS NULL \
           AND (g.kind <> 'oauth' OR g.resource = $2)",
    )
    .bind(token.hash().as_slice())
    .bind(resource)
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?;
    let (grant_id, tenant, user, role, scopes, allowlist, name, expires_at) =
        row.ok_or_else(token_invalid)?;
    sqlx::query(
        "UPDATE agent_grants SET last_used_at = now() WHERE id = $1 \
         AND (last_used_at IS NULL OR last_used_at <= now() - make_interval(secs => $2))",
    )
    .bind(grant_id)
    .bind(LAST_USED_INTERVAL.as_secs_f64())
    .execute(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(AgentPrincipal {
        grant_id,
        tenant: TenantId::from_uuid(tenant),
        user: UserId::from_uuid(user),
        role: role.parse()?,
        scopes: stored_scopes(&scopes)?,
        allowlist,
        name,
        expires_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_map_to_their_scopes() {
        assert_eq!(scope_for(Effect::Read), AgentScope::Read);
        assert_eq!(scope_for(Effect::Write), AgentScope::Propose);
        assert_eq!(LAST_USED_INTERVAL, Duration::from_secs(60));
    }

    #[test]
    fn the_actor_is_the_user_acting_as_an_agent() {
        let principal = AgentPrincipal {
            grant_id: Uuid::from_u128(1),
            tenant: TenantId::from_uuid(Uuid::from_u128(2)),
            user: UserId::from_uuid(Uuid::from_u128(3)),
            role: MembershipRole::Member,
            scopes: vec![AgentScope::Read],
            allowlist: None,
            name: "Fictional helper".into(),
            expires_at: "2026-01-02T03:04:05.000006Z".into(),
        };
        let actor = principal.actor();
        assert_eq!(actor.user_id, UserId::from_uuid(Uuid::from_u128(3)));
        assert_eq!(actor.kind, ActorKind::Agent);
    }
}
