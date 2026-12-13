#![cfg(test)]

use agents::{AgentPrincipal, CreateGrant, resolve};
use commands::execute;
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, MembershipRole as R, TenantId, UserId};
use mcp::Session;
use mcp::call::call;
use proposals::{ToolAutonomyInput, UpdateAutonomy, get_proposal};
use serde_json::{Value, json};
use sqlx::types::Uuid;

struct World {
    test_db: TestDb,
    org: TenantId,
    owner: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Fictional', 'fictional') \
                   RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "WITH u AS (INSERT INTO users (email, display_name) \
                   VALUES ('owner@example.com', 'Owner') RETURNING id) \
                   INSERT INTO memberships (organization_id, user_id, role) \
                   SELECT $1, id, 'owner' FROM u RETURNING user_id";
        let owner: Uuid = sqlx::query_scalar(sql)
            .bind(org)
            .fetch_one(pool)
            .await
            .unwrap();
        World {
            test_db,
            org: TenantId::from_uuid(org),
            owner: UserId::from_uuid(owner),
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    fn human(&self) -> Actor {
        Actor {
            user_id: self.owner,
            kind: ActorKind::Human,
        }
    }

    async fn agent(&self) -> AgentPrincipal {
        let input = CreateGrant {
            name: "Fictional agent".into(),
            scopes: vec!["tools:read".into(), "tools:propose".into()],
            tool_allowlist: None,
            expires_in_days: 30,
        };
        let created = execute(self.db(), self.human(), self.org, R::Owner, input)
            .await
            .unwrap();
        resolve(self.db(), &created.token).await.unwrap()
    }

    async fn invoice(&self) -> String {
        let sql = "WITH c AS (INSERT INTO clients (organization_id, kind, name) \
                   VALUES ($1, 'company', 'Fictional Buyer BV') RETURNING id, organization_id) \
                   INSERT INTO documents (organization_id, kind, status, client_id, locale, \
                   number, issue_date, seller, buyer) SELECT organization_id, 'invoice', \
                   'issued', id, 'nl', 'F-2026-0001', DATE '2026-04-01', '{}'::jsonb, \
                   '{}'::jsonb FROM c RETURNING id::text";
        let query = sqlx::query_scalar(sql).bind(self.org.as_uuid());
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn tool(&self, agent: &AgentPrincipal, name: &str, arguments: Value) -> Value {
        let session = Session {
            db: self.db(),
            principal: agent,
            server_name: "Ledger Lane",
        };
        let params = json!({ "name": name, "arguments": arguments });
        call(&session, Some(&params)).await.unwrap()
    }

    async fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        sqlx::query_scalar(&sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn e8_a_proposal_from_mcp_waits_for_review_and_is_untrusted() {
    let w = World::new().await;
    let update = UpdateAutonomy {
        expected_version: 0,
        deadline_days: 3,
        tools: vec![ToolAutonomyInput {
            tool: "payments.record".into(),
            level: "autonomous".into(),
            max_amount: None,
            max_amount_per_day: None,
        }],
    };
    execute(w.db(), w.human(), w.org, R::Owner, update)
        .await
        .unwrap();
    let agent = w.agent().await;
    let invoice = w.invoice().await;
    let arguments = json!({
        "document_id": invoice,
        "amount": "25.00",
        "paid_on": "2026-04-02",
        "method": "cash",
    });
    let result = w.tool(&agent, "payments.record", arguments).await;
    assert_eq!(result["isError"], false);
    let output = &result["structuredContent"];
    assert_eq!(
        (output["status"].as_str(), output["approval"].as_str()),
        (Some("pending"), Some("pending_review"))
    );
    assert_eq!(output.get("outputs"), None);
    let id: Uuid = serde_json::from_value(output["proposal_id"].clone()).unwrap();
    let proposal = get_proposal(w.db(), w.org, id).await.unwrap();
    assert!(proposal.untrusted);
    assert_eq!(proposal.origin, "mcp");
    assert_eq!(w.count("payments").await, 0);
    w.test_db.drop_db().await.unwrap();
}
