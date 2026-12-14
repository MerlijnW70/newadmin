#![cfg(test)]

use agents::{
    AgentScope, AgentToken, CreateGrant, CreatedGrant, GrantKind, GrantView, RevokeGrant,
    ValidGrant, Viewer, list_grants, validate,
};
use commands::{Command, execute};
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use serde_json::{Value, json};
use sqlx::types::Uuid;

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    owner: UserId,
    member: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db();
        let main = org(db, "fictional").await;
        let other = org(db, "elsewhere").await;
        let owner = user(db, "ann@example.com").await;
        let member = user(db, "bob@example.com").await;
        join(db, main, owner, R::Owner).await;
        join(db, main, member, R::Member).await;
        join(db, other, owner, R::Owner).await;
        World {
            test_db,
            org: main,
            other,
            owner,
            member,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn run_in<C: Command>(
        &self,
        org: TenantId,
        user: UserId,
        role: R,
        cmd: C,
    ) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, org, role, cmd).await
    }

    async fn create(&self, user: UserId, role: R, name: &str) -> AppResult<CreatedGrant> {
        self.run_in(self.org, user, role, input(name)).await
    }

    async fn revoke(&self, user: UserId, role: R, grant: Uuid) -> AppResult<GrantView> {
        self.run_in(self.org, user, role, RevokeGrant { grant_id: grant })
            .await
    }

    async fn list(&self, user: UserId, role: R) -> Vec<String> {
        let viewer = Viewer { user, role };
        let grants = list_grants(self.db(), self.org, viewer).await.unwrap();
        grants.into_iter().map(|grant| grant.name).collect()
    }

    async fn texts(&self, sql: &str) -> Vec<String> {
        sqlx::query_scalar(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }
}

async fn org(db: &Db, slug: &str) -> TenantId {
    let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
    let id = sqlx::query_scalar(sql).bind(slug).fetch_one(db.pool());
    TenantId::from_uuid(id.await.unwrap())
}

async fn user(db: &Db, email: &str) -> UserId {
    let sql = "INSERT INTO users (email, display_name) VALUES ($1, $1) RETURNING id";
    let id = sqlx::query_scalar(sql).bind(email).fetch_one(db.pool());
    UserId::from_uuid(id.await.unwrap())
}

async fn join(db: &Db, org: TenantId, user: UserId, role: R) {
    let sql = "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, $3)";
    let query = sqlx::query(sql).bind(org.as_uuid()).bind(user.as_uuid());
    query.bind(role.as_str()).execute(db.pool()).await.unwrap();
}

fn input(name: &str) -> CreateGrant {
    CreateGrant {
        name: name.into(),
        scopes: vec!["tools:read".into()],
        tool_allowlist: None,
        expires_in_days: 30,
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

fn fields(error: AppError) -> Vec<(String, &'static str, String)> {
    let fields = match error {
        AppError::Validation { fields } => Some(fields),
        _ => None,
    };
    fields
        .unwrap()
        .into_iter()
        .map(|field| (field.field, field.code.as_str(), field.message))
        .collect()
}

fn codes(input: &CreateGrant) -> Vec<&'static str> {
    fields(validate(input).unwrap_err())
        .into_iter()
        .map(|(_, code, _)| code)
        .collect()
}

#[tokio::test]
async fn create_stores_a_personal_grant_and_one_access_token_that_expires_with_it() {
    let w = World::new().await;
    let create = CreateGrant {
        name: "  Fictional helper ".into(),
        scopes: strings(&["tools:propose", "tools:read", "tools:propose"]),
        tool_allowlist: Some(strings(&["documents.list", "clients.list", "clients.list"])),
        expires_in_days: 7,
    };
    let created = w.run_in(w.org, w.member, R::Member, create).await.unwrap();
    let grant = &created.grant;
    assert_eq!(grant.kind, GrantKind::Personal);
    assert_eq!(grant.name, "Fictional helper");
    assert_eq!(grant.scopes, [AgentScope::Read, AgentScope::Propose]);
    assert_eq!(
        grant.tool_allowlist,
        Some(strings(&["clients.list", "documents.list"]))
    );
    assert_eq!(grant.user_id, w.member);
    assert_eq!(
        (grant.revoked_at.clone(), grant.last_used_at.clone()),
        (None, None)
    );
    let text = created.token.encode();
    assert_eq!(AgentToken::parse(&text), Some(created.token.clone()));
    let row: (Vec<u8>, Uuid, String, bool, bool, String) = sqlx::query_as(
        "SELECT t.token_hash, t.grant_id, t.kind, t.expires_at = g.expires_at, \
                g.expires_at = g.created_at + interval '7 days', \
                to_char(g.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') \
         FROM agent_tokens t JOIN agent_grants g ON g.id = t.grant_id",
    )
    .fetch_one(w.db().pool())
    .await
    .unwrap();
    let hash = created.token.hash().to_vec();
    let expected = (
        hash,
        grant.id,
        "access".to_string(),
        true,
        true,
        grant.created_at.clone(),
    );
    assert_eq!(row, expected);
    let kinds = w
        .texts("SELECT kind || ' ' || tenant_id::text FROM agent_grants")
        .await;
    assert_eq!(kinds, [format!("personal {}", w.org)]);
    w.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn the_audit_log_records_the_grant_but_never_the_token() {
    let w = World::new().await;
    let created = w.create(w.owner, R::Owner, "Audit probe").await.unwrap();
    w.revoke(w.owner, R::Owner, created.grant.id).await.unwrap();
    let rows: Vec<(String, String, String)> =
        sqlx::query_as("SELECT command, actor_kind, input::text FROM audit_log ORDER BY id")
            .fetch_all(w.db().pool())
            .await
            .unwrap();
    let token = created.token.encode();
    for (_, _, input) in &rows {
        assert!(!input.contains("agt_"), "{input}");
        assert!(!input.contains(token.get(4..).unwrap()), "{input}");
    }
    let recorded: Vec<Value> = rows
        .iter()
        .map(|(_, _, input)| serde_json::from_str(input).unwrap())
        .collect();
    let create = json!({ "name": "Audit probe", "scopes": ["tools:read"],
        "tool_allowlist": null, "expires_in_days": 30 });
    assert_eq!(recorded[0]["input"], create);
    assert_eq!(
        recorded[0]["output"],
        serde_json::to_value(&created.grant).unwrap()
    );
    assert_eq!(
        recorded[1]["input"],
        json!({ "grant_id": created.grant.id })
    );
    assert_eq!(recorded[1]["output"]["id"], json!(created.grant.id));
    assert!(recorded[1]["output"]["revoked_at"].is_string());
    let names: Vec<(&str, &str)> = rows
        .iter()
        .map(|(command, kind, _)| (command.as_str(), kind.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("agents.create_grant", "human"),
            ("agents.revoke_grant", "human")
        ]
    );
    w.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn owners_list_every_grant_and_members_only_their_own() {
    let w = World::new().await;
    let bookkeeper = user(w.db(), "kim@example.com").await;
    join(w.db(), w.org, bookkeeper, R::Bookkeeper).await;
    w.create(w.owner, R::Owner, "owner one").await.unwrap();
    w.create(w.member, R::Member, "member one").await.unwrap();
    w.create(w.owner, R::Owner, "owner two").await.unwrap();
    w.create(bookkeeper, R::Bookkeeper, "books").await.unwrap();
    w.run_in(w.other, w.owner, R::Owner, input("elsewhere"))
        .await
        .unwrap();
    let all = ["books", "owner two", "member one", "owner one"];
    assert_eq!(w.list(w.owner, R::Owner).await, all);
    assert_eq!(w.list(w.owner, R::Admin).await, all);
    assert_eq!(w.list(w.member, R::Member).await, ["member one"]);
    assert_eq!(w.list(bookkeeper, R::Bookkeeper).await, ["books"]);
    assert_eq!(
        w.list(w.owner, R::ReadOnly).await,
        ["owner two", "owner one"]
    );
    w.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn members_revoke_their_own_grants_and_managers_any_grant() {
    let w = World::new().await;
    let own = w.create(w.member, R::Member, "own").await.unwrap().grant.id;
    let theirs = w
        .create(w.owner, R::Owner, "theirs")
        .await
        .unwrap()
        .grant
        .id;
    let revoked = w.revoke(w.member, R::Member, own).await.unwrap();
    assert_eq!(revoked.id, own);
    assert!(revoked.revoked_at.is_some());
    assert_eq!(
        w.revoke(w.member, R::Member, theirs).await,
        Err(AppError::NotFound)
    );
    assert_eq!(
        w.revoke(w.member, R::Member, Uuid::from_u128(9)).await,
        Err(AppError::NotFound)
    );
    let member_grant = w.create(w.member, R::Member, "second").await.unwrap();
    let by_admin = w.revoke(w.owner, R::Admin, member_grant.grant.id).await;
    assert!(by_admin.unwrap().revoked_at.is_some());
    let elsewhere = w.run_in(w.other, w.owner, R::Owner, input("x")).await;
    let elsewhere = elsewhere.unwrap().grant.id;
    assert_eq!(
        w.revoke(w.owner, R::Owner, elsewhere).await,
        Err(AppError::NotFound)
    );
    let states = w
        .texts(
            "SELECT g.name || ' ' || (g.revoked_at IS NOT NULL)::text || ' ' || \
             (t.revoked_at IS NOT NULL)::text || ' ' || coalesce((t.revoked_at = g.revoked_at)::text, 'null') \
             FROM agent_grants g JOIN agent_tokens t ON t.grant_id = g.id ORDER BY g.created_at",
        )
        .await;
    assert_eq!(
        states,
        [
            "own true true true",
            "theirs false false null",
            "second true true true",
            "x false false null",
        ]
    );
    let again = w.revoke(w.member, R::Member, own).await.unwrap();
    assert_eq!(again.revoked_at, revoked.revoked_at);
    w.test_db.drop_db().await.unwrap();
}

#[test]
fn every_validation_rule_reports_its_field_code_and_message() {
    let bad = CreateGrant {
        name: " ".into(),
        scopes: vec![],
        tool_allowlist: Some(strings(&["clients.list", "nope.tool"])),
        expires_in_days: 0,
    };
    assert_eq!(
        fields(validate(&bad).unwrap_err()),
        [
            (
                "name".into(),
                "name_invalid",
                "Name must be 1 to 60 characters".into()
            ),
            (
                "scopes".into(),
                "scopes_invalid",
                "Scopes must be a non-empty list of tools:read and tools:propose".into()
            ),
            (
                "tool_allowlist".into(),
                "tool_unknown",
                "Every tool in the allowlist must be a known tool".into()
            ),
            (
                "expires_in_days".into(),
                "expiry_invalid",
                "The grant must expire in 1 to 90 days".into()
            ),
        ]
    );
}

#[test]
fn names_are_trimmed_and_one_to_sixty_characters() {
    let accepted = [("a", "a"), (" a ", "a")];
    for (name, stored) in accepted {
        assert_eq!(validate(&input(name)).unwrap().name, stored);
    }
    let sixty = "é".repeat(60);
    assert_eq!(validate(&input(&sixty)).unwrap().name, sixty);
    for name in ["", "   ", &"é".repeat(61), &"a".repeat(61)] {
        assert_eq!(codes(&input(name)), ["name_invalid"], "{name}");
    }
}

#[test]
fn scopes_must_be_known_and_not_empty() {
    let with = |scopes: &[&str]| CreateGrant {
        scopes: strings(scopes),
        ..input("x")
    };
    let read = validate(&with(&["tools:read"])).unwrap().scopes;
    assert_eq!(read, [AgentScope::Read]);
    let propose = validate(&with(&["tools:propose"])).unwrap().scopes;
    assert_eq!(propose, [AgentScope::Propose]);
    for scopes in [
        &[][..],
        &["tools:write"],
        &["tools:read", "admin"],
        &["TOOLS:READ"],
    ] {
        assert_eq!(codes(&with(scopes)), ["scopes_invalid"], "{scopes:?}");
    }
}

#[test]
fn the_allowlist_only_names_registered_tools() {
    let with = |names: Option<&[&str]>| CreateGrant {
        tool_allowlist: names.map(strings),
        ..input("x")
    };
    assert_eq!(validate(&with(None)).unwrap().tool_allowlist, None);
    assert_eq!(
        validate(&with(Some(&[]))).unwrap().tool_allowlist,
        Some(vec![])
    );
    let every: Vec<&str> = tools::registry().iter().map(|spec| spec.name).collect();
    let mut sorted = strings(&every);
    sorted.sort();
    assert_eq!(
        validate(&with(Some(&every))).unwrap().tool_allowlist,
        Some(sorted)
    );
    for names in [
        &["clients.lists"][..],
        &["clients.list", "Clients.list"],
        &[""],
    ] {
        assert_eq!(codes(&with(Some(names))), ["tool_unknown"], "{names:?}");
    }
}

#[test]
fn expiry_is_one_to_ninety_days() {
    let with = |days: i64| CreateGrant {
        expires_in_days: days,
        ..input("x")
    };
    for days in [1, 2, 89, 90] {
        let valid = validate(&with(days)).unwrap();
        let expected = ValidGrant {
            name: "x".into(),
            scopes: vec![AgentScope::Read],
            tool_allowlist: None,
            expires_in_days: i32::try_from(days).unwrap(),
        };
        assert_eq!(valid, expected);
    }
    let huge = i64::from(i32::MAX) + 1;
    for days in [i64::MIN, -1, 0, 91, huge, i64::MAX] {
        assert_eq!(codes(&with(days)), ["expiry_invalid"], "{days}");
    }
}

#[tokio::test]
async fn validation_fails_with_422_and_writes_nothing() {
    let w = World::new().await;
    let bad = CreateGrant {
        expires_in_days: 91,
        ..input("x")
    };
    let error = w.run_in(w.org, w.owner, R::Owner, bad).await.unwrap_err();
    assert_eq!(error.status_code(), 422);
    assert_eq!(
        w.texts("SELECT name FROM agent_grants").await,
        Vec::<String>::new()
    );
    w.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn the_twenty_sixth_active_grant_is_refused_until_one_ends() {
    let w = World::new().await;
    let mut first = Vec::new();
    for index in 0..25 {
        let created = w.create(w.member, R::Member, &format!("g{index}")).await;
        first.push(created.unwrap().grant.id);
    }
    let refused = w.create(w.member, R::Member, "extra").await.unwrap_err();
    assert_eq!(refused.code(), "grant_limit");
    assert_eq!(refused.status_code(), 409);
    w.create(w.owner, R::Owner, "owner").await.unwrap();
    w.run_in(w.other, w.owner, R::Owner, input("other"))
        .await
        .unwrap();
    w.revoke(w.member, R::Member, first[0]).await.unwrap();
    w.create(w.member, R::Member, "after revoke").await.unwrap();
    assert_eq!(
        w.create(w.member, R::Member, "extra")
            .await
            .unwrap_err()
            .code(),
        "grant_limit"
    );
    sqlx::query("UPDATE agent_grants SET expires_at = now() WHERE id = $1")
        .bind(first[1])
        .execute(w.db().pool())
        .await
        .unwrap();
    w.create(w.member, R::Member, "after expiry").await.unwrap();
    w.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_user_outside_the_organization_cannot_create_a_grant() {
    let w = World::new().await;
    let stranger = user(w.db(), "eve@example.com").await;
    let refused = w.create(stranger, R::Owner, "x").await;
    assert_eq!(refused.unwrap_err(), AppError::Forbidden);
    w.test_db.drop_db().await.unwrap();
}
