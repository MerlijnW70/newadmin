#![cfg(test)]

pub mod support;

use ai::{ChatInput, run_turn};
use config::AiSettings;
use db::TestDb;
use kernel::{MembershipRole as R, TenantId, UserId};
use serde_json::json;
use support::{Scripted, end, tool_use};
use uuid::Uuid;

const SECRET: &str = "zebra-quartz-4471";
const REPLY: &str = "I prepared a new client for you to approve.";

#[tokio::test]
async fn e6_a_chat_proposal_records_its_provenance_but_not_the_message() {
    let test_db = TestDb::create().await.unwrap();
    let pool = test_db.db().pool();
    let sql = "INSERT INTO organizations (name, slug) VALUES ('Fictional Ledger BV', 'ledger') \
               RETURNING id";
    let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
    let sql = format!(
        "WITH u AS (INSERT INTO users (email, display_name) VALUES ('ann@x.test', 'U') \
         RETURNING id) INSERT INTO memberships (organization_id, user_id, role) \
         SELECT '{org}', id, 'owner' FROM u RETURNING user_id"
    );
    let user: Uuid = sqlx::query_scalar(&sql).fetch_one(pool).await.unwrap();
    let client = json!({ "input": { "kind": "company", "name": "Fictional Bakery BV" } });
    let script = Scripted::new(vec![
        tool_use("tu_1", "clients_create", client),
        end(&[REPLY]),
    ]);
    let input = ChatInput {
        message: format!("Please add the bakery, code {SECRET}"),
        document_id: None,
    };
    let settings = AiSettings::default();
    let (tenant, actor) = (TenantId::from_uuid(org), UserId::from_uuid(user));
    let outcome = run_turn(
        test_db.db(),
        &script,
        &settings,
        actor,
        tenant,
        R::Owner,
        input,
    )
    .await
    .unwrap();
    assert_eq!(outcome.reply, REPLY);
    let proposal = outcome.proposal.unwrap();
    assert_eq!(proposal.origin, "chat");
    assert_eq!(proposal.model.as_deref(), Some("scripted-model"));
    assert_eq!(proposal.rationale.as_deref(), Some(REPLY));
    let sql = "SELECT id, model FROM ai_usage";
    let usage: Vec<(Uuid, String)> = sqlx::query_as(sql).fetch_all(pool).await.unwrap();
    assert_eq!(
        usage,
        [(proposal.usage_id.unwrap(), "scripted-model".into())]
    );
    let sql = "SELECT origin, model, rationale, usage_id FROM ai_proposals";
    let stored: (String, String, String, Uuid) = sqlx::query_as(sql).fetch_one(pool).await.unwrap();
    assert_eq!(
        stored,
        (
            "chat".into(),
            "scripted-model".into(),
            REPLY.into(),
            usage[0].0
        )
    );
    let sql = "SELECT table_name::text FROM information_schema.tables \
               WHERE table_schema = 'public' AND table_type = 'BASE TABLE'";
    let tables: Vec<String> = sqlx::query_scalar(sql).fetch_all(pool).await.unwrap();
    assert!(tables.contains(&"audit_log".to_string()));
    for table in tables {
        let sql = format!("SELECT count(*) FROM \"{table}\" t WHERE t::text LIKE $1");
        let query = sqlx::query_scalar(&sql).bind(format!("%{SECRET}%"));
        let found: i64 = query.fetch_one(pool).await.unwrap();
        assert_eq!(found, 0, "{table}");
    }
    test_db.drop_db().await.unwrap();
}
