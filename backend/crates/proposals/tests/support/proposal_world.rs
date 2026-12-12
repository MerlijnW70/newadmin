use commands::{Command, execute};
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R};
use kernel::{TenantId, UserId};
use proposals::{
    CreateProposal, Proposal, ProposalStepInput, RejectProposal, UpdateProposal, list_proposals,
};
use serde_json::{Value, json};
use sqlx::types::Uuid;

pub struct World {
    pub test_db: TestDb,
    pub org: TenantId,
    pub other: TenantId,
    pub user: UserId,
}

impl World {
    pub async fn new() -> World {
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
            org: orgs[0],
            other: orgs[1],
            user: UserId::from_uuid(user),
            test_db,
        }
    }

    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub async fn run_in<C: Command>(&self, org: TenantId, role: R, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, org, role, cmd).await
    }

    pub async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        self.run_in(self.org, R::Owner, cmd).await
    }

    pub async fn create(&self, summary: &str) -> Proposal {
        self.run(create(summary, vec![client_step("Fictional Bakery")]))
            .await
            .unwrap()
    }

    pub async fn audit(&self) -> Vec<(String, String, Option<String>, Value)> {
        let sql = "SELECT command, outcome, error_code, input::text FROM audit_log ORDER BY id";
        let rows: Vec<(String, String, Option<String>, String)> = sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap();
        rows.into_iter()
            .map(|(c, o, e, i)| (c, o, e, serde_json::from_str(&i).unwrap()))
            .collect()
    }

    pub async fn listed(&self, status: Option<&str>, attention: Option<bool>) -> Vec<String> {
        let found = list_proposals(
            self.db(),
            self.org,
            status.map(String::from),
            attention,
            None,
        );
        let found = found.await.unwrap().into_iter();
        found
            .map(|p| p.summary + if p.overdue { "!" } else { "" })
            .collect()
    }

    pub async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

pub fn step(tool: &str, input: Value) -> ProposalStepInput {
    ProposalStepInput {
        tool: tool.into(),
        input,
    }
}

pub fn client_step(name: &str) -> ProposalStepInput {
    step(
        "clients.create",
        json!({ "input": { "kind": "company", "name": name } }),
    )
}

pub fn create(summary: &str, steps: Vec<ProposalStepInput>) -> CreateProposal {
    CreateProposal {
        summary: summary.into(),
        steps,
        ..Default::default()
    }
}

pub fn update(p: &Proposal, summary: &str, steps: Vec<ProposalStepInput>) -> UpdateProposal {
    UpdateProposal {
        id: p.id,
        expected_version: p.version,
        summary: summary.into(),
        steps,
    }
}

pub fn reject(id: Uuid, expected_version: i32) -> RejectProposal {
    RejectProposal {
        id,
        expected_version,
    }
}

pub fn code(result: AppResult<Proposal>) -> &'static str {
    result.unwrap_err().code().as_str()
}
