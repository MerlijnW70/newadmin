#![cfg(test)]

use agents::{
    AgentPrincipal, AgentScope, AgentToken, CreateGrant, CreatedGrant, Viewer, list_grants, resolve,
};
use commands::execute;
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppError, MembershipRole as R, TenantId, UserId};
use sqlx::types::Uuid;
use tools::{Effect, registry};

const READONLY_TOOLS: [&str; 12] = [
    "clients.list",
    "clients.get",
    "documents.list",
    "documents.get",
    "payments.list",
    "receivables.list",
    "peppol.transmissions",
    "inbox.list",
    "inbox.get",
    "mail.messages",
    "reminders.list",
    "documents.price_history",
];

struct World {
    test_db: TestDb,
    org: TenantId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Fictional', 'fictional') \
                   RETURNING id";
        let id = sqlx::query_scalar(sql).fetch_one(test_db.db().pool()).await;
        World {
            org: TenantId::from_uuid(id.unwrap()),
            test_db,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn member(&self, email: &str, role: R) -> UserId {
        let sql = "INSERT INTO users (email, display_name) VALUES ($1, $1) RETURNING id";
        let id = sqlx::query_scalar(sql)
            .bind(email)
            .fetch_one(self.db().pool());
        let user = UserId::from_uuid(id.await.unwrap());
        let sql = "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, $3)";
        sqlx::query(sql)
            .bind(self.org.as_uuid())
            .bind(user.as_uuid())
            .bind(role.as_str())
            .execute(self.db().pool())
            .await
            .unwrap();
        user
    }

    async fn grant(&self, user: UserId, role: R, scopes: &[&str]) -> CreatedGrant {
        let actor = Actor {
            user_id: user,
            kind: ActorKind::Human,
        };
        let input = CreateGrant {
            name: "Fictional agent".into(),
            scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
            tool_allowlist: None,
            expires_in_days: 30,
        };
        execute(self.db(), actor, self.org, role, input)
            .await
            .unwrap()
    }

    async fn sql(&self, sql: &str, id: Uuid) {
        sqlx::query(sql)
            .bind(id)
            .execute(self.db().pool())
            .await
            .unwrap();
    }

    async fn last_used(&self, grant: Uuid) -> Option<String> {
        let sql = "SELECT to_char(last_used_at, 'YYYY-MM-DD HH24:MI:SS.US') FROM agent_grants \
                   WHERE id = $1";
        let query = sqlx::query_scalar(sql).bind(grant);
        query.fetch_one(self.db().pool()).await.unwrap()
    }
}

fn invalid() -> AppError {
    AppError::Unauthenticated {
        code: "agent_token_invalid",
    }
}

fn principal(role: R, scopes: &[AgentScope], allowlist: Option<&[&str]>) -> AgentPrincipal {
    AgentPrincipal {
        grant_id: Uuid::from_u128(1),
        tenant: TenantId::from_uuid(Uuid::from_u128(2)),
        user: UserId::from_uuid(Uuid::from_u128(3)),
        role,
        scopes: scopes.to_vec(),
        allowlist: allowlist.map(|names| names.iter().map(|name| name.to_string()).collect()),
        name: "Fictional agent".into(),
        expires_at: "2026-01-02T03:04:05.000006Z".into(),
    }
}

fn names(principal: &AgentPrincipal) -> Vec<&'static str> {
    principal
        .tools()
        .into_iter()
        .map(|tool| tool.name)
        .collect()
}

fn registry_names(effect: Option<Effect>) -> Vec<&'static str> {
    registry()
        .iter()
        .filter(|tool| effect.is_none_or(|effect| tool.effect == effect))
        .map(|tool| tool.name)
        .collect()
}

#[tokio::test]
async fn a_valid_token_resolves_to_the_current_role_and_grant() {
    let w = World::new().await;
    let admin = w.member("ann@example.com", R::Admin).await;
    let created = w
        .grant(admin, R::Admin, &["tools:read", "tools:propose"])
        .await;
    let found = resolve(w.db(), &created.token).await.unwrap();
    let expected = AgentPrincipal {
        grant_id: created.grant.id,
        tenant: w.org,
        user: admin,
        role: R::Admin,
        scopes: vec![AgentScope::Read, AgentScope::Propose],
        allowlist: None,
        name: "Fictional agent".into(),
        expires_at: created.grant.expires_at.clone(),
    };
    assert_eq!(found, expected);
    assert_eq!(
        found.actor(),
        Actor {
            user_id: admin,
            kind: ActorKind::Agent
        }
    );
    let sql = "UPDATE memberships SET role = 'readonly' WHERE user_id = $1";
    w.sql(sql, admin.as_uuid()).await;
    let lowered = resolve(w.db(), &created.token).await.unwrap();
    assert_eq!(lowered.role, R::ReadOnly);
    assert_eq!(names(&lowered), READONLY_TOOLS);
    w.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn every_failure_is_agent_token_invalid() {
    let w = World::new().await;
    let ann = w.member("ann@example.com", R::Owner).await;
    let bob = w.member("bob@example.com", R::Member).await;
    let cy = w.member("cy@example.com", R::Member).await;
    let unknown = AgentToken::generate();
    assert_eq!(resolve(w.db(), &unknown).await, Err(invalid()));
    let cases = [
        "UPDATE agent_tokens SET revoked_at = now() WHERE grant_id = $1",
        "UPDATE agent_tokens SET expires_at = now() WHERE grant_id = $1",
        "UPDATE agent_grants SET revoked_at = now() WHERE id = $1",
        "UPDATE agent_grants SET expires_at = now() WHERE id = $1",
        "UPDATE agent_tokens SET kind = 'refresh' WHERE grant_id = $1",
    ];
    for sql in cases {
        let created = w.grant(ann, R::Owner, &["tools:read"]).await;
        assert!(resolve(w.db(), &created.token).await.is_ok(), "{sql}");
        w.sql(sql, created.grant.id).await;
        assert_eq!(
            resolve(w.db(), &created.token).await,
            Err(invalid()),
            "{sql}"
        );
    }
    let disabled = w.grant(bob, R::Member, &["tools:read"]).await;
    assert!(resolve(w.db(), &disabled.token).await.is_ok());
    let sql = "UPDATE users SET disabled_at = now() WHERE id = $1";
    w.sql(sql, bob.as_uuid()).await;
    assert_eq!(resolve(w.db(), &disabled.token).await, Err(invalid()));
    let removed = w.grant(cy, R::Member, &["tools:read"]).await;
    assert!(resolve(w.db(), &removed.token).await.is_ok());
    let sql = "DELETE FROM memberships WHERE user_id = $1";
    w.sql(sql, cy.as_uuid()).await;
    assert_eq!(resolve(w.db(), &removed.token).await, Err(invalid()));
    w.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn last_used_is_written_at_most_once_a_minute() {
    let w = World::new().await;
    let ann = w.member("ann@example.com", R::Owner).await;
    let created = w.grant(ann, R::Owner, &["tools:read"]).await;
    let id = created.grant.id;
    assert_eq!(w.last_used(id).await, None);
    resolve(w.db(), &created.token).await.unwrap();
    let first = w.last_used(id).await;
    assert!(first.is_some());
    resolve(w.db(), &created.token).await.unwrap();
    assert_eq!(w.last_used(id).await, first);
    let sql =
        "UPDATE agent_grants SET last_used_at = now() - interval '59.5 seconds' WHERE id = $1";
    w.sql(sql, id).await;
    let recent = w.last_used(id).await;
    resolve(w.db(), &created.token).await.unwrap();
    assert_eq!(w.last_used(id).await, recent);
    let sql =
        "UPDATE agent_grants SET last_used_at = now() - interval '60.5 seconds' WHERE id = $1";
    w.sql(sql, id).await;
    let stale = w.last_used(id).await;
    resolve(w.db(), &created.token).await.unwrap();
    let touched = w.last_used(id).await;
    assert!(touched > stale, "{touched:?} {stale:?}");
    let viewer = Viewer {
        user: ann,
        role: R::Owner,
    };
    let listed = list_grants(w.db(), w.org, viewer).await.unwrap();
    assert!(listed[0].last_used_at.is_some());
    w.test_db.drop_db().await.unwrap();
}

#[test]
fn scopes_select_the_effects_the_role_permits() {
    use AgentScope::{Propose, Read};
    let owner_read = principal(R::Owner, &[Read], None);
    assert_eq!(names(&owner_read), registry_names(Some(Effect::Read)));
    assert!(names(&owner_read).contains(&"bank.list_transactions"));
    let owner_write = principal(R::Owner, &[Propose], None);
    assert_eq!(names(&owner_write), registry_names(Some(Effect::Write)));
    let owner_both = principal(R::Owner, &[Read, Propose], None);
    assert_eq!(names(&owner_both), registry_names(None));
    let readonly = principal(R::ReadOnly, &[Read, Propose], None);
    assert_eq!(names(&readonly), READONLY_TOOLS);
    assert_eq!(
        names(&principal(R::ReadOnly, &[Propose], None)),
        Vec::<&str>::new()
    );
    let member = principal(R::Member, &[Read, Propose], None);
    let member_names = names(&member);
    assert!(member_names.contains(&"clients.list"));
    assert!(!member_names.contains(&"bank.list_transactions"));
    for tool in registry() {
        let allowed = kernel::role_allows(R::Member, tool.permission);
        assert_eq!(member.allows(tool), allowed, "{}", tool.name);
    }
}

#[test]
fn the_allowlist_narrows_further() {
    use AgentScope::{Propose, Read};
    let listed = ["clients.list", "bank.list_transactions", "documents.get"];
    let member = principal(R::Member, &[Read], Some(&listed));
    assert_eq!(names(&member), ["clients.list", "documents.get"]);
    let mixed = ["clients.create", "clients.get"];
    let read_only = principal(R::Owner, &[Read], Some(&mixed));
    assert_eq!(names(&read_only), ["clients.get"]);
    let both = principal(R::Owner, &[Read, Propose], Some(&mixed));
    assert_eq!(names(&both), ["clients.get", "clients.create"]);
    let empty = principal(R::Owner, &[Read, Propose], Some(&[]));
    assert_eq!(names(&empty), Vec::<&str>::new());
}
