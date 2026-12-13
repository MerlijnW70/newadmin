#![cfg(test)]

use commands::{SubjectType, TrailEntry, execute, subject_trail};
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use proposals::model::Origin;
use proposals::{
    CreateProposal, Proposal, ProposalStepInput, ToolAutonomyInput, UpdateAutonomy, apply_proposal,
    settle,
};
use serde_json::{Value, json};
use sqlx::types::Uuid;

const MODEL: &str = "fictional-model-1";

struct World {
    test_db: TestDb,
    org: TenantId,
    author: UserId,
    approver: UserId,
}

type Stamp = (String, String, Option<String>, Option<Uuid>, Option<String>);

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Alpha', 'alpha') RETURNING id";
        let org = TenantId::from_uuid(sqlx::query_scalar(sql).fetch_one(pool).await.unwrap());
        let mut users = Vec::new();
        for email in ["ann@x.test", "bob@x.test"] {
            let sql = "INSERT INTO users (email, display_name) VALUES ($1, 'U') RETURNING id";
            let id = sqlx::query_scalar(sql).bind(email).fetch_one(pool).await;
            users.push(UserId::from_uuid(id.unwrap()));
        }
        World {
            test_db,
            org,
            author: users[0],
            approver: users[1],
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    fn human(&self) -> Actor {
        Actor {
            user_id: self.author,
            kind: ActorKind::Human,
        }
    }

    async fn create(&self, cmd: CreateProposal) -> AppResult<Proposal> {
        execute(self.db(), self.human(), self.org, R::Owner, cmd).await
    }

    async fn propose(&self, steps: Vec<ProposalStepInput>) -> Proposal {
        self.create(command(steps, Some(MODEL))).await.unwrap()
    }

    async fn autonomous(&self, tools: &[&str]) {
        let tools = tools.iter().map(|tool| ToolAutonomyInput {
            tool: tool.to_string(),
            level: "autonomous".into(),
            max_amount: None,
            max_amount_per_day: None,
        });
        let cmd = UpdateAutonomy {
            expected_version: 0,
            deadline_days: 3,
            tools: tools.collect(),
        };
        execute(self.db(), self.human(), self.org, R::Owner, cmd)
            .await
            .unwrap();
    }

    async fn trail(&self, subject: SubjectType, id: Uuid) -> Vec<TrailEntry> {
        subject_trail(self.db(), self.org, subject, id)
            .await
            .unwrap()
    }

    async fn stamps(&self, command: &str) -> Vec<Stamp> {
        let sql = "SELECT actor_kind, outcome, error_code, proposal_id, ai_model FROM audit_log \
                   WHERE command = $1 ORDER BY id";
        let query = sqlx::query_as(sql).bind(command);
        query.fetch_all(self.db().pool()).await.unwrap()
    }

    async fn usage(&self) -> Uuid {
        let sql = "INSERT INTO ai_usage (organization_id, user_id, mode, model, rounds) \
                   VALUES ($1, $2, 'demo', $3, 1) RETURNING id";
        let query = sqlx::query_scalar(sql)
            .bind(self.org.as_uuid())
            .bind(self.author.as_uuid())
            .bind(MODEL);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn command(steps: Vec<ProposalStepInput>, model: Option<&str>) -> CreateProposal {
    CreateProposal {
        summary: "Add a bakery with an invoice".into(),
        steps,
        rationale: Some("  The user asked for a bakery.  ".into()),
        origin: Origin::Chat,
        model: model.map(String::from),
        usage_id: None,
        untrusted: false,
    }
}

fn steps(client: Value) -> Vec<ProposalStepInput> {
    let header = json!({ "client_id": client });
    vec![
        ProposalStepInput {
            tool: "clients.create".into(),
            input: json!({ "input": { "kind": "company", "name": "Fictional Bakery BV" } }),
        },
        ProposalStepInput {
            tool: "documents.create".into(),
            input: json!({ "kind": "invoice", "header": header }),
        },
    ]
}

fn chained() -> Vec<ProposalStepInput> {
    steps(json!({ "$step": 0, "$pointer": "/id" }))
}

async fn assert_e5(w: &World, applied: &Proposal) {
    assert_eq!(applied.status, "applied");
    let client = applied.steps[0].output.clone().unwrap();
    let document = applied.steps[1].output.clone().unwrap();
    let client_id: Uuid = serde_json::from_value(client["id"].clone()).unwrap();
    let document_id: Uuid = serde_json::from_value(document["id"].clone()).unwrap();
    let rows = w.trail(SubjectType::Client, client_id).await;
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.entry.command, "clients.create");
    assert_eq!(row.entry.actor_kind, "ai");
    assert_eq!(row.proposal_id, Some(applied.id));
    assert_eq!(row.ai_model.as_deref(), Some(MODEL));
    assert_eq!(row.entry.input["output"], client);
    assert_eq!(client["name"], "Fictional Bakery BV");
    let rows = w.trail(SubjectType::Document, document_id).await;
    let found: Vec<_> = rows
        .iter()
        .map(|r| (r.entry.command.as_str(), r.proposal_id, r.subject_id))
        .collect();
    assert_eq!(
        found,
        [("documents.create", Some(applied.id), Some(document_id))]
    );
    assert_eq!(rows[0].entry.input["output"], document);
    let rows = w.trail(SubjectType::Proposal, applied.id).await;
    let commands: Vec<&str> = rows.iter().map(|r| r.entry.command.as_str()).collect();
    assert_eq!(commands, ["ai.create_proposal"]);
    assert_eq!(rows[0].entry.actor_kind, "human");
    assert_eq!(rows[0].proposal_id, None);
    let applied_rows = w.stamps("ai.apply_proposal").await;
    assert_eq!(applied_rows.len(), 1);
    assert_eq!(applied_rows[0].3, Some(applied.id));
    assert_eq!(applied_rows[0].4, None);
}

#[tokio::test]
async fn e5_a_human_apply_leaves_a_trail_per_subject() {
    let w = World::new().await;
    let proposal = w.propose(chained()).await;
    let applied = apply_proposal(w.db(), w.approver, w.org, R::Owner, proposal.id, 1)
        .await
        .unwrap();
    assert_eq!(applied.approval, "human_approved");
    assert_e5(&w, &applied).await;
    assert_eq!(w.stamps("ai.apply_proposal").await[0].0, "human");
    w.drop().await;
}

#[tokio::test]
async fn e5_an_auto_apply_leaves_the_same_trail() {
    let w = World::new().await;
    w.autonomous(&["clients.create", "documents.create"]).await;
    let proposal = w.propose(chained()).await;
    let applied = settle(w.db(), w.author, w.org, R::Owner, proposal.id)
        .await
        .unwrap();
    assert_eq!(applied.approval, "auto_approved");
    assert_e5(&w, &applied).await;
    assert_eq!(w.stamps("ai.apply_proposal").await[0].0, "ai");
    w.drop().await;
}

#[tokio::test]
async fn r4_a_failed_step_is_stamped_with_the_proposal_and_model() {
    let w = World::new().await;
    let proposal = w.propose(steps(json!(Uuid::from_u128(9)))).await;
    let failed = apply_proposal(w.db(), w.approver, w.org, R::Owner, proposal.id, 1)
        .await
        .unwrap();
    assert_eq!(
        (failed.status.as_str(), failed.failed_step),
        ("failed", Some(1))
    );
    let model = Some(MODEL.to_string());
    let stamps = w.stamps("documents.create").await;
    let code = failed.error_code.clone();
    assert_eq!(
        stamps,
        [(
            "ai".into(),
            "error".into(),
            code.clone(),
            Some(proposal.id),
            model
        )]
    );
    let stamps = w.stamps("ai.apply_proposal").await;
    let error = (
        "human".into(),
        "error".into(),
        code,
        Some(proposal.id),
        None,
    );
    assert_eq!(stamps, [error]);
    let unmodelled = w.create(command(chained(), None)).await.unwrap();
    apply_proposal(w.db(), w.approver, w.org, R::Owner, unmodelled.id, 1)
        .await
        .unwrap();
    let stamps = w.stamps("clients.create").await;
    assert_eq!(stamps.len(), 1);
    assert_eq!(
        (stamps[0].3, stamps[0].4.clone()),
        (Some(unmodelled.id), None)
    );
    w.drop().await;
}

#[tokio::test]
async fn r5_provenance_is_stored_and_exposed() {
    let w = World::new().await;
    let usage = w.usage().await;
    let cmd = CreateProposal {
        usage_id: Some(usage),
        ..command(chained(), Some(MODEL))
    };
    let created = w.create(cmd).await.unwrap();
    assert_eq!(created.origin, "chat");
    assert_eq!(created.model.as_deref(), Some(MODEL));
    assert_eq!(
        created.rationale.as_deref(),
        Some("The user asked for a bakery.")
    );
    assert_eq!(created.usage_id, Some(usage));
    let audit = w.trail(SubjectType::Proposal, created.id).await;
    assert_eq!(
        audit[0].entry.input["output"],
        serde_json::to_value(&created).unwrap()
    );
    for (origin, label) in [(Origin::Api, "api"), (Origin::Mcp, "mcp")] {
        let cmd = CreateProposal {
            origin,
            rationale: Some("   ".into()),
            ..command(chained(), None)
        };
        let created = w.create(cmd).await.unwrap();
        assert_eq!(created.origin, label);
        assert_eq!(
            (created.model, created.rationale, created.usage_id),
            (None, None, None)
        );
    }
    let longest = "r".repeat(4000);
    let cmd = CreateProposal {
        rationale: Some(longest.clone()),
        ..command(chained(), None)
    };
    assert_eq!(w.create(cmd).await.unwrap().rationale, Some(longest));
    let cmd = CreateProposal {
        rationale: Some("r".repeat(4001)),
        ..command(chained(), None)
    };
    let AppError::Validation { fields } = w.create(cmd).await.unwrap_err() else {
        unreachable!()
    };
    let found: Vec<_> = fields
        .iter()
        .map(|f| (f.field.as_str(), f.code.as_str()))
        .collect();
    assert_eq!(found, [("rationale", "invalid_length")]);
    w.drop().await;
}
