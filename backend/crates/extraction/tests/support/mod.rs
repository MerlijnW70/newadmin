use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use ai::provider::Completion;
use ai::{MessagesRequest, MessagesResponse, Mode, Provider, Usage};
use commands::execute;
use config::AiSettings;
use db::{Db, TestDb};
use extraction::extract;
use inbox::UploadInboxDocument;
use kernel::{Actor, ActorKind, AppResult, MembershipRole, TenantId, UserId};
use proposals::Proposal;
use serde_json::{Value, json};
use uuid::Uuid;

pub const PDF: &[u8] = include_bytes!("../../../inbox/tests/fixtures/tiny.pdf");
pub const PNG: &[u8] = include_bytes!("../../../inbox/tests/fixtures/tiny.png");
pub const JPEG: &[u8] = include_bytes!("../../../inbox/tests/fixtures/tiny.jpg");
pub const SMALL: &str = "claude-small-test";
pub const LARGE: &str = "claude-large-test";
pub const ORG_NAME: &str = "Fictional Atelier Zuid";
pub const ORG_EMAIL: &str = "office@example.com";
pub const ORG_COC: &str = "90123456";
pub const WAIT: Duration = Duration::from_secs(60);

pub struct Scripted {
    mode: Mode,
    queue: Mutex<VecDeque<AppResult<MessagesResponse>>>,
    requests: Mutex<Vec<MessagesRequest>>,
}

impl Scripted {
    pub fn new(script: Vec<AppResult<MessagesResponse>>) -> Scripted {
        Scripted::with_mode(Mode::Live, script)
    }

    pub fn with_mode(mode: Mode, script: Vec<AppResult<MessagesResponse>>) -> Scripted {
        Scripted {
            mode,
            queue: Mutex::new(script.into()),
            requests: Mutex::new(Vec::new()),
        }
    }

    pub fn requests(&self) -> Vec<MessagesRequest> {
        self.requests.lock().unwrap().clone()
    }

    pub fn models(&self) -> Vec<String> {
        self.requests().into_iter().map(|r| r.model).collect()
    }
}

impl Provider for Scripted {
    fn mode(&self) -> Mode {
        self.mode
    }

    fn model(&self) -> &str {
        "scripted-model"
    }

    fn complete<'a>(&'a self, request: &'a MessagesRequest) -> Completion<'a> {
        self.requests.lock().unwrap().push(request.clone());
        let next = self.queue.lock().unwrap().pop_front().unwrap();
        Box::pin(async move { next })
    }
}

pub fn usage(n: u64) -> Usage {
    Usage {
        input_tokens: 100 * n,
        output_tokens: 10 * n,
        cache_read_input_tokens: n,
        cache_creation_input_tokens: 2 * n,
    }
}

pub fn fields() -> Value {
    json!({
        "kind": "invoice",
        "number": "SUP-2026-0301",
        "issue_date": "2026-05-04",
        "due_date": "2026-06-03",
        "currency": "EUR",
        "supplier_name": "Fictional Paper BV",
        "supplier_vat": "BE0123456749",
        "supplier_coc": "0123456749",
        "payee_iban": "DE89370400440532013000",
        "lines": [
            { "description": "Fictional paper", "quantity": "3", "line_extension_cents": 9000 },
            { "description": "Fictional ink", "quantity": "0.5", "line_extension_cents": 1000 },
        ],
        "line_extension_cents": 10000,
        "tax_exclusive_cents": 10000,
        "tax_cents": 2100,
        "tax_inclusive_cents": 12100,
        "payable_cents": 12100,
    })
}

pub fn with(changes: &[(&str, Value)]) -> Value {
    let mut value = fields();
    for (key, changed) in changes {
        value[*key] = changed.clone();
    }
    value
}

pub fn respond(content: Vec<Value>, n: u64) -> AppResult<MessagesResponse> {
    Ok(MessagesResponse {
        content,
        stop_reason: "tool_use".into(),
        usage: usage(n),
    })
}

pub fn call_with(input: Value, n: u64) -> AppResult<MessagesResponse> {
    let content = vec![
        json!({ "type": "text", "text": "Reading." }),
        json!({ "type": "tool_use", "id": format!("toolu_{n}"), "name": "record_fields", "input": input }),
    ];
    respond(content, n)
}

pub fn no_call(n: u64) -> AppResult<MessagesResponse> {
    respond(
        vec![json!({ "type": "text", "text": "I cannot read it." })],
        n,
    )
}

pub struct World {
    test_db: TestDb,
    pub tenant: TenantId,
    pub user: UserId,
}

impl World {
    pub async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let sql = "INSERT INTO organizations (name, slug, email, coc_number) \
                   VALUES ($1, 'atelier', $2, $3) RETURNING id";
        let tenant: Uuid = sqlx::query_scalar(sql)
            .bind(ORG_NAME)
            .bind(ORG_EMAIL)
            .bind(ORG_COC)
            .fetch_one(test_db.db().pool())
            .await
            .unwrap();
        let sql = "INSERT INTO users (email, display_name) VALUES ($1, 'Ann') RETURNING id";
        let user: Uuid = sqlx::query_scalar(sql)
            .bind("ann@example.com")
            .fetch_one(test_db.db().pool())
            .await
            .unwrap();
        World {
            test_db,
            tenant: TenantId::from_uuid(tenant),
            user: UserId::from_uuid(user),
        }
    }

    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub fn actor(&self) -> Actor {
        Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        }
    }

    pub async fn upload(&self, name: &str, bytes: &[u8]) -> Uuid {
        let command = UploadInboxDocument::new(Some(name.into()), bytes.to_vec());
        let role = MembershipRole::Member;
        let stored = execute(self.db(), self.actor(), self.tenant, role, command).await;
        stored.unwrap().id
    }

    pub fn settings() -> AiSettings {
        AiSettings {
            extract_model_small: SMALL.into(),
            extract_model_large: LARGE.into(),
            max_tokens: 4096,
            ..AiSettings::default()
        }
    }

    pub async fn extract(&self, provider: &Scripted, inbox_id: Uuid) -> AppResult<Proposal> {
        self.extract_as(provider, MembershipRole::Member, inbox_id)
            .await
    }

    pub async fn extract_as(
        &self,
        provider: &Scripted,
        role: MembershipRole,
        inbox_id: Uuid,
    ) -> AppResult<Proposal> {
        let caller = (self.actor(), role);
        let settings = World::settings();
        let running = extract(
            self.db(),
            provider,
            &settings,
            self.tenant,
            caller,
            inbox_id,
        );
        tokio::time::timeout(WAIT, running).await.unwrap()
    }

    pub async fn usage_rows(&self) -> Vec<(Uuid, String, String, i32, i64, i64, i64, i64)> {
        let sql = "SELECT id, mode, model, rounds, input_tokens, output_tokens, \
                   cache_read_input_tokens, cache_creation_input_tokens \
                   FROM ai_usage ORDER BY created_at, id";
        let found = sqlx::query_as(sql);
        found.fetch_all(self.db().pool()).await.unwrap()
    }

    pub async fn proposal_count(&self) -> i64 {
        let sql = "SELECT count(*) FROM ai_proposals";
        let found = sqlx::query_scalar(sql);
        found.fetch_one(self.db().pool()).await.unwrap()
    }

    pub async fn audits(&self) -> Vec<(String, String, Option<String>, Value, Option<Uuid>)> {
        let sql = "SELECT actor_kind, outcome, error_code, input, proposal_id \
                   FROM audit_log WHERE command = 'inbox.extract' ORDER BY id";
        let found = sqlx::query_as(sql);
        found.fetch_all(self.db().pool()).await.unwrap()
    }

    pub async fn audit_models(&self) -> Vec<Option<String>> {
        let sql = "SELECT ai_model FROM audit_log WHERE command = 'inbox.extract' ORDER BY id";
        let found = sqlx::query_scalar(sql);
        found.fetch_all(self.db().pool()).await.unwrap()
    }

    pub async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}
