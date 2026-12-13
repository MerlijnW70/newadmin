use commands::execute;
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, TenantId, UserId};
use proposals::{
    CreateProposal, Proposal, ProposalStepInput, ToolAutonomyInput, UpdateAutonomy, apply_proposal,
    settle,
};
use serde_json::{Value, json};

pub type Audit<U, I> = (Option<U>, String, String, String, Option<String>, I);
pub type AuditRow = Audit<UserId, Value>;

pub struct World {
    pub test_db: TestDb,
    pub org: TenantId,
    pub author: UserId,
    pub approver: UserId,
}

impl World {
    pub async fn new() -> World {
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

    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub async fn propose(&self, steps: Vec<ProposalStepInput>) -> Proposal {
        let actor = Actor {
            user_id: self.author,
            kind: ActorKind::Human,
        };
        let cmd = CreateProposal {
            summary: "Draft an invoice".into(),
            steps,
            ..Default::default()
        };
        execute(self.db(), actor, self.org, R::Owner, cmd)
            .await
            .unwrap()
    }

    pub async fn set_policy(&self, tools: &[(&str, &str, Option<&str>)]) {
        let actor = Actor {
            user_id: self.author,
            kind: ActorKind::Human,
        };
        let tools = tools.iter().map(|(tool, level, max)| ToolAutonomyInput {
            tool: tool.to_string(),
            level: level.to_string(),
            max_amount: max.map(String::from),
            max_amount_per_day: None,
        });
        let cmd = UpdateAutonomy {
            expected_version: 0,
            deadline_days: 3,
            tools: tools.collect(),
        };
        execute(self.db(), actor, self.org, R::Owner, cmd)
            .await
            .unwrap();
    }

    pub async fn settled(&self, steps: Vec<ProposalStepInput>) -> Proposal {
        let p = self.propose(steps).await;
        settle(self.db(), self.author, self.org, R::Owner, p.id)
            .await
            .unwrap()
    }

    pub async fn apply_as(&self, role: R, p: &Proposal) -> AppResult<Proposal> {
        apply_proposal(self.db(), self.approver, self.org, role, p.id, p.version).await
    }

    pub async fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        sqlx::query_scalar(&sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    pub async fn audit(&self) -> Vec<AuditRow> {
        let sql = "SELECT actor_user_id, actor_kind, command, outcome, error_code, input::text \
                   FROM audit_log WHERE command <> 'ai.create_proposal' ORDER BY id";
        let rows: Vec<Audit<sqlx::types::Uuid, String>> = sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap();
        rows.into_iter()
            .map(|(u, k, c, o, e, i)| {
                (
                    u.map(UserId::from_uuid),
                    k,
                    c,
                    o,
                    e,
                    serde_json::from_str(&i).unwrap(),
                )
            })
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

pub fn reference(step: u64, pointer: &str) -> Value {
    json!({ "$step": step, "$pointer": pointer })
}

pub fn line(description: &str) -> Value {
    json!({
        "description": description,
        "quantity": "2",
        "unit": "hour",
        "unit_price": "50.00",
        "vat": { "category": "S", "basis_points": 2100 },
    })
}

pub fn chain(description: &str, client_pointer: &str) -> Vec<ProposalStepInput> {
    let client = json!({ "input": { "kind": "company", "name": "Fictional Bakery BV" } });
    let header = json!({ "client_id": reference(0, client_pointer) });
    let add = json!({
        "id": reference(1, "/id"),
        "expected_version": reference(1, "/version"),
        "line": line(description),
    });
    vec![
        step("clients.create", client),
        step(
            "documents.create",
            json!({ "kind": "invoice", "header": header }),
        ),
        step("documents.add_line", add),
    ]
}
