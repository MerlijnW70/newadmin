use super::{Scripted, end, tool_use};
use ai::{ChatInput, ChatOutcome, MessagesRequest, Provider, Usage, run_turn};
use config::AiSettings;
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, TenantId, UserId};
use proposals::Proposal;
use serde_json::{Value, json};
use tools::dispatch;
use uuid::Uuid;

pub async fn one(db: &Db, sql: &str) -> Uuid {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

pub fn names(request: &MessagesRequest) -> Vec<String> {
    request.tools.iter().map(|t| t.name.clone()).collect()
}

pub fn chat(message: &str, document_id: Option<Uuid>) -> ChatInput {
    let message = message.into();
    ChatInput {
        message,
        document_id,
    }
}

pub struct World {
    pub test_db: TestDb,
    pub org: TenantId,
    pub owner: UserId,
    pub reader: UserId,
}

impl World {
    pub async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let sql = "INSERT INTO organizations (name, slug, default_locale) \
                   VALUES ('Fictional Ledger BV', 'fictional-ledger', 'en') RETURNING id";
        let org = one(test_db.db(), sql).await;
        let mut users = Vec::new();
        for (email, locale, role) in [("ann", "nl", "owner"), ("rob", "en", "readonly")] {
            let sql = format!(
                "WITH u AS (INSERT INTO users (email, display_name, locale) \
                 VALUES ('{email}@x.test', 'U', '{locale}') RETURNING id) \
                 INSERT INTO memberships (organization_id, user_id, role) \
                 SELECT '{org}', id, '{role}' FROM u RETURNING user_id"
            );
            users.push(UserId::from_uuid(one(test_db.db(), &sql).await));
        }
        World {
            org: TenantId::from_uuid(org),
            owner: users[0],
            reader: users[1],
            test_db,
        }
    }

    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub async fn turn(&self, p: &dyn Provider, role: R, message: &str) -> AppResult<ChatOutcome> {
        let user = [self.owner, self.reader][usize::from(role == R::ReadOnly)];
        self.turn_with(p, user, self.org, role, chat(message, None))
            .await
    }

    pub async fn turn_with(
        &self,
        p: &dyn Provider,
        user: UserId,
        org: TenantId,
        role: R,
        input: ChatInput,
    ) -> AppResult<ChatOutcome> {
        let settings = AiSettings {
            max_tokens: 4096,
            ..AiSettings::default()
        };
        run_turn(self.db(), p, &settings, user, org, role, input).await
    }

    pub async fn settled(&self, calls: &[(&str, Value)]) -> Proposal {
        let calls = calls
            .iter()
            .map(|(name, input)| tool_use("tu", name, input.clone()));
        let mut script: Vec<_> = calls.collect();
        script.push(end(&["Done."]));
        let outcome = self.turn(&Scripted::new(script), R::Owner, "Add").await;
        outcome.unwrap().proposal.unwrap()
    }

    pub async fn human(&self, tool: &str, input: Value) -> Value {
        let actor = Actor {
            user_id: self.owner,
            kind: ActorKind::Human,
        };
        dispatch(self.db(), actor, self.org, R::Owner, tool, input)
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

    pub async fn usage_rows(&self) -> Vec<Value> {
        let sql = "SELECT (to_jsonb(u) - 'id' - 'created_at' - 'seq')::text FROM ai_usage u";
        let rows: Vec<String> = sqlx::query_scalar(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap();
        rows.iter()
            .map(|r| serde_json::from_str(r).unwrap())
            .collect()
    }

    pub fn row(&self, mode: &str, model: &str, rounds: u32, usage: Usage) -> Value {
        let mut row = serde_json::to_value(usage).unwrap();
        let extra = json!({ "organization_id": self.org, "user_id": self.owner, "mode": mode });
        row.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        row["model"] = json!(model);
        row["rounds"] = json!(rounds);
        row
    }

    pub async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

pub fn client_input() -> Value {
    json!({ "input": { "kind": "company", "name": "Fictional Bakery BV" } })
}

pub fn reference(step: u64) -> Value {
    json!({ "$step": step, "$pointer": "/id" })
}
