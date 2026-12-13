use commands::{Command, execute};
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, TenantId, UserId};
use proposals::{
    CreateProposal, Proposal, ProposalStepInput, ToolAutonomyInput, UpdateAutonomy, autonomy_view,
    settle,
};
use serde_json::{Value, json};

pub type Rule<'a> = (&'a str, &'a str, Option<&'a str>, Option<&'a str>);

pub struct World {
    pub test_db: TestDb,
    pub org: TenantId,
    pub owner: UserId,
    pub admin: UserId,
    pub reader: UserId,
    pub member: UserId,
}

impl World {
    pub async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Alpha', 'alpha') RETURNING id";
        let org = TenantId::from_uuid(sqlx::query_scalar(sql).fetch_one(pool).await.unwrap());
        let mut users = Vec::new();
        for email in [
            "owner@example.com",
            "admin@example.com",
            "reader@example.com",
            "member@example.com",
        ] {
            let sql = "INSERT INTO users (email, display_name) VALUES ($1, 'U') RETURNING id";
            let id = sqlx::query_scalar(sql).bind(email).fetch_one(pool).await;
            users.push(UserId::from_uuid(id.unwrap()));
        }
        World {
            test_db,
            org,
            owner: users[0],
            admin: users[1],
            reader: users[2],
            member: users[3],
        }
    }

    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub async fn run<C: Command>(&self, user: UserId, role: R, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, self.org, role, cmd).await
    }

    pub async fn set_policy(&self, rules: &[Rule<'_>]) {
        let version = autonomy_view(self.db(), self.org).await.unwrap().version;
        let tools = rules
            .iter()
            .map(|(tool, level, max, per_day)| ToolAutonomyInput {
                tool: tool.to_string(),
                level: level.to_string(),
                max_amount: max.map(String::from),
                max_amount_per_day: per_day.map(String::from),
            })
            .collect();
        let cmd = UpdateAutonomy {
            expected_version: version,
            deadline_days: 3,
            tools,
        };
        self.run(self.owner, R::Owner, cmd).await.unwrap();
    }

    pub async fn propose(&self, user: UserId, role: R, steps: Vec<ProposalStepInput>) -> Proposal {
        let cmd = CreateProposal {
            summary: "Fictional work".into(),
            steps,
            ..Default::default()
        };
        self.run(user, role, cmd).await.unwrap()
    }

    pub async fn settled(&self, steps: Vec<ProposalStepInput>) -> Proposal {
        let proposal = self.propose(self.owner, R::Owner, steps).await;
        settle(self.db(), self.owner, self.org, R::Owner, proposal.id)
            .await
            .unwrap()
    }

    pub async fn invoice(&self) -> Value {
        let sql = "WITH c AS (INSERT INTO clients (organization_id, kind, name) \
                   VALUES ($1, 'company', 'Fictional Buyer BV') RETURNING id, organization_id) \
                   INSERT INTO documents (organization_id, kind, status, client_id, locale, \
                   number, issue_date, seller, buyer) SELECT organization_id, 'invoice', \
                   'issued', id, 'nl', 'F-2026-0001', DATE '2026-04-01', '{}'::jsonb, \
                   '{}'::jsonb FROM c RETURNING id::text";
        let query = sqlx::query_scalar::<_, String>(sql).bind(self.org.as_uuid());
        json!(query.fetch_one(self.db().pool()).await.unwrap())
    }

    pub async fn client(&self) -> Value {
        let sql = "INSERT INTO clients (organization_id, kind, name, email, phone) \
                   VALUES ($1, 'company', 'Fictional Bakery BV', 'bakery@example.com', \
                   '+32 2 000 00 00') RETURNING id::text";
        let query = sqlx::query_scalar::<_, String>(sql).bind(self.org.as_uuid());
        json!(query.fetch_one(self.db().pool()).await.unwrap())
    }

    pub async fn text(&self, sql: &str) -> String {
        sqlx::query_scalar(sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    pub async fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        sqlx::query_scalar(&sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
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

pub fn payment(invoice: &Value, amount: &str) -> ProposalStepInput {
    let input = json!({
        "document_id": invoice,
        "amount": amount,
        "paid_on": "2026-04-02",
        "method": "cash",
    });
    step("payments.record", input)
}

pub fn client_update(id: &Value, email: &str, phone: &str, notes: &str) -> ProposalStepInput {
    let input = json!({
        "kind": "company",
        "name": "Fictional Bakery BV",
        "email": email,
        "phone": phone,
        "notes": notes,
    });
    step(
        "clients.update",
        json!({ "id": id, "expected_version": 1, "input": input }),
    )
}
