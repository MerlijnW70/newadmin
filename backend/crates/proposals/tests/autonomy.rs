#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppError, AppResult, FieldError, MembershipRole as R};
use kernel::{TenantId, UserId};
use proposals::{
    AutonomyPolicy, AutonomyView, CreateProposal, Level, ProposalStepInput, ToolAutonomyInput,
    ToolPolicy, UpdateAutonomy, autonomy_view, get_proposal, load_policy, settle,
};
use serde_json::{Value, json};
use tools::{Effect, registry};

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    user: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let mut orgs = Vec::new();
        for slug in ["alpha", "beta"] {
            let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
            let id = sqlx::query_scalar(sql).bind(slug).fetch_one(pool).await;
            orgs.push(TenantId::from_uuid(id.unwrap()));
        }
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@x.test', 'A') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            test_db,
            org: orgs[0],
            other: orgs[1],
            user: UserId::from_uuid(user),
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn run_in<C: Command>(&self, org: TenantId, role: R, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, org, role, cmd).await
    }

    async fn update(
        &self,
        version: i32,
        days: i32,
        tools: &[(&str, &str, Option<&str>)],
    ) -> AppResult<AutonomyView> {
        self.run_in(self.org, R::Owner, update(version, days, tools))
            .await
    }

    async fn policy(&self, org: TenantId) -> AutonomyPolicy {
        let mut tx = self.db().tenant_tx(org).await.unwrap();
        let policy = load_policy(tx.conn()).await.unwrap();
        tx.commit().await.unwrap();
        policy
    }

    async fn scalar(&self, sql: &str) -> Value {
        let text: String = sqlx::query_scalar(sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap();
        serde_json::from_str(&text).unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn update(version: i32, days: i32, tools: &[(&str, &str, Option<&str>)]) -> UpdateAutonomy {
    UpdateAutonomy {
        expected_version: version,
        deadline_days: days,
        tools: tools
            .iter()
            .map(|(tool, level, max)| ToolAutonomyInput {
                tool: tool.to_string(),
                level: level.to_string(),
                max_amount: max.map(String::from),
                max_amount_per_day: None,
            })
            .collect(),
    }
}

fn fields(result: AppResult<AutonomyView>) -> Vec<(String, &'static str)> {
    match result {
        Err(AppError::Validation { fields }) => fields
            .into_iter()
            .map(|FieldError { field, code, .. }| (field, code.as_str()))
            .collect(),
        other => panic!("expected Err(AppError::Validation), got {other:?}"),
    }
}

fn levels(view: &AutonomyView) -> Vec<(&str, &str, Option<&str>)> {
    view.tools
        .iter()
        .filter(|tool| tool.level != "propose" || tool.max_amount.is_some())
        .map(|t| (t.tool.as_str(), t.level.as_str(), t.max_amount.as_deref()))
        .collect()
}

fn client_step() -> ProposalStepInput {
    ProposalStepInput {
        tool: "clients.create".into(),
        input: json!({ "input": { "kind": "company", "name": "Fictional Bakery BV" } }),
    }
}

#[tokio::test]
async fn defaults_list_every_write_tool_as_propose() {
    let w = World::new().await;
    let view = autonomy_view(w.db(), w.org).await.unwrap();
    assert_eq!((view.version, view.deadline_days), (0, 3));
    let writes: Vec<(&str, bool)> = registry()
        .iter()
        .filter(|spec| spec.effect == Effect::Write)
        .map(|spec| (spec.name, spec.auto_allowed))
        .collect();
    let listed: Vec<(&str, bool)> = view
        .tools
        .iter()
        .map(|tool| (tool.tool.as_str(), tool.auto_allowed))
        .collect();
    assert_eq!(listed, writes);
    assert!(
        view.tools
            .iter()
            .all(|t| t.level == "propose" && t.max_amount.is_none())
    );
    assert_eq!(w.policy(w.org).await, AutonomyPolicy::default());
    w.drop().await;
}

#[tokio::test]
async fn update_replaces_the_tool_set_and_increments_the_version() {
    let w = World::new().await;
    let first = w
        .update(
            0,
            5,
            &[
                ("payments.record", "autonomous", Some("500")),
                ("clients.create", "notify", None),
                ("documents.issue", "propose", None),
            ],
        )
        .await
        .unwrap();
    assert_eq!((first.version, first.deadline_days), (1, 5));
    assert_eq!(
        levels(&first),
        [
            ("clients.create", "notify", None),
            ("payments.record", "autonomous", Some("500.00")),
        ]
    );
    assert_eq!(first, autonomy_view(w.db(), w.org).await.unwrap());
    let policy = w.policy(w.org).await;
    assert_eq!((policy.version, policy.deadline_days), (1, 5));
    let record = policy.tools.iter().find(|t| t.tool == "payments.record");
    let expected = ToolPolicy {
        tool: "payments.record".into(),
        level: Level::Autonomous,
        max_cents: Some(50_000),
        max_cents_per_day: None,
    };
    assert_eq!(record, Some(&expected));
    let second = w
        .update(1, 10, &[("documents.create", "autonomous", Some("0.01"))])
        .await
        .unwrap();
    assert_eq!((second.version, second.deadline_days), (2, 10));
    assert_eq!(
        levels(&second),
        [("documents.create", "autonomous", Some("0.01"))]
    );
    let third = w.update(2, 1, &[]).await.unwrap();
    assert_eq!(
        (third.version, third.deadline_days, levels(&third)),
        (3, 1, vec![])
    );
    for stale in [0, 2, 4] {
        let error = w.update(stale, 3, &[]).await.unwrap_err();
        assert_eq!(error.code(), "stale_version", "{stale}");
    }
    let fresh = w.run_in(w.other, R::Owner, update(1, 3, &[])).await;
    assert_eq!(fresh.unwrap_err().code(), "stale_version");
    let audit = w
        .scalar(
            "SELECT json_agg(json_build_array(command, input->'output', actor_kind) ORDER BY id)::text \
             FROM audit_log WHERE outcome = 'ok'",
        )
        .await;
    let row = |v: i32| json!(["ai.update_autonomy", { "version": v }, "human"]);
    assert_eq!(audit, json!([row(1), row(2), row(3)]));
    let stored = w
        .scalar("SELECT json_build_array(updated_by, version)::text FROM ai_autonomy")
        .await;
    assert_eq!(stored, json!([w.user, 3]));
    w.drop().await;
}

#[tokio::test]
async fn every_validation_code_is_reported_together() {
    let w = World::new().await;
    let tools = [
        ("members.invite", "autonomous", None),
        ("clients.list", "notify", None),
        ("clients.create", "always", None),
        ("documents.issue", "autonomous", None),
        ("payments.void", "notify", None),
        ("payments.record", "autonomous", Some("0")),
        ("documents.create", "notify", Some("-5.00")),
        ("documents.add_line", "notify", Some("1.001")),
        ("clients.update", "notify", Some("ten")),
        ("clients.create", "propose", None),
    ];
    let expected = [
        ("deadline_days", "invalid_range"),
        ("tools[0].tool", "unknown_tool"),
        ("tools[1].tool", "write_tool_required"),
        ("tools[2].level", "invalid_level"),
        ("tools[3].level", "approval_required"),
        ("tools[4].level", "approval_required"),
        ("tools[5].max_amount", "invalid_amount"),
        ("tools[6].max_amount", "invalid_amount"),
        ("tools[7].max_amount", "invalid_amount"),
        ("tools[8].max_amount", "invalid_amount"),
        ("tools", "duplicate_tool"),
    ]
    .map(|(field, code)| (field.to_string(), code));
    assert_eq!(fields(w.update(0, 0, &tools).await), expected);
    assert_eq!(fields(w.update(0, 11, &[]).await), [expected[0].clone()]);
    let fine = [
        ("documents.issue", "propose", None),
        ("payments.record", "notify", Some("0.01")),
    ];
    assert_eq!(w.update(0, 1, &fine).await.unwrap().version, 1);
    assert_eq!(w.update(1, 10, &[]).await.unwrap().version, 2);
    w.drop().await;
}

#[tokio::test]
async fn only_org_managers_may_update_and_policies_stay_in_their_tenant() {
    let w = World::new().await;
    let tools = [("clients.create", "autonomous", None)];
    for role in [R::Member, R::Bookkeeper, R::ReadOnly] {
        let denied = w.run_in(w.org, role, update(0, 4, &tools)).await;
        assert_eq!(denied.unwrap_err().code(), "permission_denied", "{role:?}");
    }
    assert_eq!(autonomy_view(w.db(), w.org).await.unwrap().version, 0);
    let mine = w.update(0, 4, &tools).await.unwrap();
    assert_eq!(levels(&mine), [("clients.create", "autonomous", None)]);
    let theirs = autonomy_view(w.db(), w.other).await.unwrap();
    assert_eq!(
        (theirs.version, theirs.deadline_days, levels(&theirs)),
        (0, 3, vec![])
    );
    assert_eq!(w.policy(w.other).await, AutonomyPolicy::default());
    let other = update(0, 7, &[("documents.create", "notify", None)]);
    let other = w.run_in(w.other, R::Admin, other).await.unwrap();
    assert_eq!((other.version, other.deadline_days), (1, 7));
    assert_eq!(levels(&other), [("documents.create", "notify", None)]);
    let still = autonomy_view(w.db(), w.org).await.unwrap();
    assert_eq!(still, mine);
    w.drop().await;
}

#[tokio::test]
async fn the_deadline_follows_the_policy_and_e6_settlement_happens_only_at_creation() {
    let w = World::new().await;
    let create = || CreateProposal {
        summary: "Add a bakery".into(),
        steps: vec![client_step()],
        ..Default::default()
    };
    let days = "SELECT to_json(extract(day FROM due_at - created_at)::int)::text \
                FROM ai_proposals ORDER BY seq DESC LIMIT 1";
    let early = w.run_in(w.org, R::Owner, create()).await.unwrap();
    assert_eq!(w.scalar(days).await, json!(3));
    let settled = settle(w.db(), w.user, w.org, R::Owner, early.id)
        .await
        .unwrap();
    assert_eq!(settled, early);
    w.update(0, 7, &[("clients.create", "autonomous", None)])
        .await
        .unwrap();
    let later = w.run_in(w.org, R::Owner, create()).await.unwrap();
    assert_eq!(w.scalar(days).await, json!(7));
    assert_eq!(
        (later.status.as_str(), later.approval.as_str()),
        ("pending", "pending_review")
    );
    let stored = get_proposal(w.db(), w.org, early.id).await.unwrap();
    assert_eq!(stored, early);
    assert_eq!(stored.approval, "pending_review");
    let applied = settle(w.db(), w.user, w.org, R::Owner, later.id)
        .await
        .unwrap();
    assert_eq!(
        (applied.status.as_str(), applied.approval.as_str()),
        ("applied", "auto_approved")
    );
    assert_eq!(applied.policy_version, Some(1));
    w.update(1, 7, &[]).await.unwrap();
    let kept = get_proposal(w.db(), w.org, later.id).await.unwrap();
    assert_eq!(kept, applied);
    w.drop().await;
}

#[tokio::test]
async fn r3_the_daily_maximum_is_stored_validated_and_cleared() {
    let w = World::new().await;
    let tool = |max: Option<&str>, per_day: Option<&str>| ToolAutonomyInput {
        tool: "payments.record".into(),
        level: "autonomous".into(),
        max_amount: max.map(String::from),
        max_amount_per_day: per_day.map(String::from),
    };
    let input = |tools: Vec<ToolAutonomyInput>, version: i32| UpdateAutonomy {
        expected_version: version,
        deadline_days: 3,
        tools,
    };
    for bad in ["0", "-1.00", "1.001", "ten"] {
        let result = w.run_in(w.org, R::Owner, input(vec![tool(None, Some(bad))], 0));
        let expected = ("tools[0].max_amount_per_day".to_string(), "invalid_amount");
        assert_eq!(fields(result.await), [expected], "{bad}");
    }
    let both = input(vec![tool(Some("x"), Some("y"))], 0);
    let found = fields(w.run_in(w.org, R::Owner, both).await);
    let names: Vec<&str> = found.iter().map(|(field, _)| field.as_str()).collect();
    assert_eq!(
        names,
        ["tools[0].max_amount", "tools[0].max_amount_per_day"]
    );
    let view = w.run_in(
        w.org,
        R::Owner,
        input(vec![tool(Some("100"), Some("500.5"))], 0),
    );
    let view = view.await.unwrap();
    let record = view
        .tools
        .iter()
        .find(|t| t.tool == "payments.record")
        .unwrap();
    assert_eq!(record.max_amount.as_deref(), Some("100.00"));
    assert_eq!(record.max_amount_per_day.as_deref(), Some("500.50"));
    let stored = w.policy(w.org).await;
    let expected = ToolPolicy {
        tool: "payments.record".into(),
        level: Level::Autonomous,
        max_cents: Some(10_000),
        max_cents_per_day: Some(50_050),
    };
    assert_eq!(stored.tools, [expected]);
    let only_day = w.run_in(w.org, R::Owner, input(vec![tool(None, Some("7"))], 1));
    only_day.await.unwrap();
    let stored = w.policy(w.org).await;
    assert_eq!(stored.tools[0].max_cents, None);
    assert_eq!(stored.tools[0].max_cents_per_day, Some(700));
    w.run_in(w.org, R::Owner, input(vec![], 2)).await.unwrap();
    let cleared = w.policy(w.org).await;
    assert_eq!(
        (cleared.tools[0].level, cleared.tools[0].max_cents_per_day),
        (Level::Propose, None)
    );
    let view = autonomy_view(w.db(), w.org).await.unwrap();
    assert!(view.tools.iter().all(|t| t.max_amount_per_day.is_none()));
    w.drop().await;
}
