#![cfg(test)]

use commands::execute;
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, MembershipRole as R, TenantId, UserId};
use proposals::model::Origin;
use proposals::{CreateProposal, Proposal, ProposalStepInput, UpdateProposal};
use serde_json::json;
use sqlx::types::Uuid;

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Alpha', 'alpha') RETURNING id";
        let org = TenantId::from_uuid(sqlx::query_scalar(sql).fetch_one(pool).await.unwrap());
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@x.test', 'Ann') \
                   RETURNING id";
        let user = UserId::from_uuid(sqlx::query_scalar(sql).fetch_one(pool).await.unwrap());
        World { test_db, org, user }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    fn actor(&self, kind: ActorKind) -> Actor {
        Actor {
            user_id: self.user,
            kind,
        }
    }

    async fn propose(&self) -> Proposal {
        let cmd = CreateProposal {
            summary: "Add a bakery".into(),
            steps: steps("Fictional Bakery BV"),
            rationale: None,
            origin: Origin::Chat,
            model: Some("fictional-model-1".into()),
            usage_id: None,
            untrusted: false,
        };
        let actor = self.actor(ActorKind::Ai);
        execute(self.db(), actor, self.org, R::Owner, cmd)
            .await
            .unwrap()
    }

    async fn update(&self, kind: ActorKind, proposal: &Proposal, name: &str) -> Proposal {
        let cmd = UpdateProposal {
            id: proposal.id,
            expected_version: proposal.version,
            summary: format!("Add {name}"),
            steps: steps(name),
        };
        execute(self.db(), self.actor(kind), self.org, R::Owner, cmd)
            .await
            .unwrap()
    }

    async fn edits(&self, id: Uuid) -> (i32, i32) {
        let sql = "SELECT human_edits, version FROM ai_proposals WHERE id = $1";
        let query = sqlx::query_as(sql).bind(id);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn steps(name: &str) -> Vec<ProposalStepInput> {
    vec![ProposalStepInput {
        tool: "clients.create".into(),
        input: json!({ "input": { "kind": "company", "name": name } }),
    }]
}

#[tokio::test]
async fn r2_a_new_proposal_has_no_human_edits() {
    let w = World::new().await;
    let proposal = w.propose().await;
    assert_eq!(w.edits(proposal.id).await, (0, 1));
    w.drop().await;
}

#[tokio::test]
async fn r2_each_human_update_counts_one_edit_and_bumps_the_version() {
    let w = World::new().await;
    let proposal = w.propose().await;
    let first = w.update(ActorKind::Human, &proposal, "Bakery One").await;
    assert_eq!(first.version, 2);
    assert_eq!(w.edits(proposal.id).await, (1, 2));
    let second = w.update(ActorKind::Human, &first, "Bakery Two").await;
    assert_eq!(second.version, 3);
    assert_eq!(second.summary, "Add Bakery Two");
    assert_eq!(w.edits(proposal.id).await, (2, 3));
    w.drop().await;
}

#[tokio::test]
async fn r2_ai_and_agent_updates_bump_the_version_without_counting_an_edit() {
    let w = World::new().await;
    let proposal = w.propose().await;
    let by_ai = w.update(ActorKind::Ai, &proposal, "Bakery Ai").await;
    assert_eq!(by_ai.version, 2);
    assert_eq!(w.edits(proposal.id).await, (0, 2));
    let by_agent = w.update(ActorKind::Agent, &by_ai, "Bakery Agent").await;
    assert_eq!(by_agent.version, 3);
    assert_eq!(by_agent.summary, "Add Bakery Agent");
    assert_eq!(w.edits(proposal.id).await, (0, 3));
    let by_human = w.update(ActorKind::Human, &by_agent, "Bakery Human").await;
    assert_eq!(by_human.version, 4);
    assert_eq!(w.edits(proposal.id).await, (1, 4));
    w.drop().await;
}
