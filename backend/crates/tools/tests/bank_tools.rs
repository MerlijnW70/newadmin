#![cfg(test)]

use commands::{Batch, execute};
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, Permission, TenantId, UserId};
use payments::document_payments;
use proposals::{
    CreateProposal, ProposalStepInput, ToolAutonomyInput, UpdateAutonomy, apply_proposal, settle,
};
use serde_json::{Value, json};
use sqlx::types::Uuid;
use tools::{Effect, dispatch, dispatch_in, registry, tool};

const ACCOUNT: &str = "BE68539007547034";
const PAYER: &str = "DE89370400440532013000";

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
    invoice: Uuid,
    statement: Uuid,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Alpha', 'alpha') RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) VALUES ('ai@x.test', 'A') RETURNING id";
        let user: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "WITH c AS (INSERT INTO clients (organization_id, kind, name) \
                   VALUES ($1, 'company', 'Fictional Bakery BV') RETURNING id, organization_id) \
                   INSERT INTO documents (organization_id, kind, status, client_id, locale, \
                   number, issue_date, seller, buyer, source_tax_exclusive, source_vat_total, \
                   source_payable) SELECT organization_id, 'invoice', 'imported', id, 'nl', \
                   'F-2026-0001', DATE '2026-01-05', '{}'::jsonb, '{}'::jsonb, 150, 0, 150 \
                   FROM c RETURNING id";
        let invoice = sqlx::query_scalar(sql).bind(org).fetch_one(pool).await;
        let sql = "INSERT INTO bank_statements (organization_id, account_iban, statement_ref, \
                   file_sha256, imported_by) VALUES ($1, $2, 'S-1', repeat('a', 64), $3) \
                   RETURNING id";
        let query = sqlx::query_scalar(sql).bind(org).bind(ACCOUNT).bind(user);
        let statement = query.fetch_one(pool).await.unwrap();
        World {
            test_db,
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
            invoice: invoice.unwrap(),
            statement,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    fn actor(&self) -> Actor {
        Actor {
            user_id: self.user,
            kind: ActorKind::Ai,
        }
    }

    async fn transaction(&self, position: i32, amount: &str) -> Uuid {
        let sql = "INSERT INTO bank_transactions (organization_id, statement_id, position, \
                   booking_date, amount, counterparty_name, counterparty_iban, remittance, \
                   bank_ref) VALUES ($1, $2, $3, DATE '2026-01-15', $4::numeric, \
                   'Fictional Bakery BV', $5, 'Invoice F-2026-0001', 'BANKREF-1') RETURNING id";
        sqlx::query_scalar(sql)
            .bind(self.org.as_uuid())
            .bind(self.statement)
            .bind(position)
            .bind(amount)
            .bind(PAYER)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    async fn call_as(&self, role: R, name: &str, input: Value) -> AppResult<Value> {
        dispatch(self.db(), self.actor(), self.org, role, name, input).await
    }

    async fn call(&self, name: &str, input: Value) -> AppResult<Value> {
        self.call_as(R::Owner, name, input).await
    }

    async fn pay(&self, amount: &str) -> Value {
        let input = json!({ "document_id": self.invoice, "amount": amount, "paid_on": "2026-01-15", "method": "bank_transfer" });
        self.call("payments.record", input).await.unwrap()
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

fn spec(name: &str) -> (Effect, Permission, bool) {
    let found = tool(name).unwrap();
    (found.effect, found.permission, found.auto_allowed)
}

#[tokio::test]
async fn r2_the_bank_tools_are_registered_after_receivables_and_never_auto_allowed() {
    let names: Vec<&str> = registry().iter().map(|spec| spec.name).collect();
    let run = [
        "receivables.list",
        "bank.list_transactions",
        "bank.match_transaction",
        "bank.ignore_transaction",
    ];
    assert!(names.windows(run.len()).any(|window| window == run));
    let bank: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| name.starts_with("bank."))
        .collect();
    assert_eq!(bank, run[1..]);
    let issue = Permission::InvoicesIssue;
    assert_eq!(spec("bank.list_transactions"), (Effect::Read, issue, false));
    assert_eq!(
        spec("bank.match_transaction"),
        (Effect::Write, issue, false)
    );
    assert_eq!(
        spec("bank.ignore_transaction"),
        (Effect::Write, issue, false)
    );
    let schema = &tool("bank.list_transactions").unwrap().input_schema;
    let mut fields: Vec<&String> = schema["properties"].as_object().unwrap().keys().collect();
    fields.sort();
    assert_eq!(fields, ["limit", "offset", "statement_id", "status"]);
    let schema = &tool("bank.match_transaction").unwrap().input_schema;
    assert_eq!(schema["required"], json!(["transaction_id", "payment_ids"]));
    let schema = &tool("bank.ignore_transaction").unwrap().input_schema;
    assert_eq!(schema["required"], json!(["transaction_id", "reason"]));
}

#[tokio::test]
async fn r2_list_transactions_reads_the_page_with_suggestions() {
    let w = World::new().await;
    let open = w.transaction(1, "150.00").await;
    let other = w.transaction(2, "9.00").await;
    let page = w
        .call("bank.list_transactions", json!({ "status": "unmatched" }))
        .await
        .unwrap();
    assert_eq!(page["count"], 2);
    assert_eq!(page["items"][0]["id"], json!(open));
    assert_eq!(page["items"][0]["counterparty_iban"], PAYER);
    let suggestion = &page["items"][0]["suggestions"][0];
    assert_eq!(suggestion["document_id"], json!(w.invoice));
    assert_eq!(suggestion["outstanding"], "150.00");
    assert_eq!(page["items"][0]["auto_matchable"], true);
    assert_eq!(page["items"][1]["id"], json!(other));
    let paged = json!({ "statement_id": w.statement, "limit": 1, "offset": 1 });
    let paged = w.call("bank.list_transactions", paged).await.unwrap();
    assert_eq!(paged["count"], 2);
    assert_eq!(paged["items"][0]["id"], json!(other));
    assert_eq!(paged["items"].as_array().unwrap().len(), 1);
    let none = json!({ "statement_id": Uuid::from_u128(4) });
    let none = w.call("bank.list_transactions", none).await.unwrap();
    assert_eq!(none["count"], 0);
    let bad = w
        .call("bank.list_transactions", json!({ "status": "open" }))
        .await;
    assert_eq!(bad.unwrap_err().code(), "invalid_status");
    for role in [R::ReadOnly, R::Member] {
        let denied = w.call_as(role, "bank.list_transactions", json!({})).await;
        assert_eq!(denied.unwrap_err().code(), "permission_denied", "{role:?}");
    }
    let bookkeeper = w.call_as(R::Bookkeeper, "bank.list_transactions", json!({}));
    assert_eq!(bookkeeper.await.unwrap()["count"], 2);
    let mut batch = Batch::begin(w.db(), w.actor(), w.org, R::Owner)
        .await
        .unwrap();
    let read = dispatch_in(&mut batch, "bank.list_transactions", json!({})).await;
    assert_eq!(read.unwrap_err().code(), "write_tool_required");
    batch.commit().await.unwrap();
    w.drop().await;
}

#[tokio::test]
async fn r2_match_and_ignore_run_through_dispatch_and_dispatch_in() {
    let w = World::new().await;
    let first = w.transaction(1, "150.00").await;
    let second = w.transaction(2, "9.00").await;
    let third = w.transaction(3, "150.00").await;
    let payment = w.pay("150.00").await;
    let input = json!({ "transaction_id": first, "payment_ids": [payment["id"]] });
    let matched = w.call("bank.match_transaction", input).await.unwrap();
    assert_eq!(matched["status"], "matched");
    assert_eq!(matched["payment_ids"], json!([payment["id"]]));
    let again = json!({ "transaction_id": third, "payment_ids": [payment["id"]] });
    let again = w.call("bank.match_transaction", again).await;
    assert_eq!(again.unwrap_err().code(), "payment_already_linked");
    let member = json!({ "transaction_id": second, "reason": "Private transfer" });
    let denied = w
        .call_as(R::Member, "bank.ignore_transaction", member)
        .await;
    assert_eq!(denied.unwrap_err().code(), "permission_denied");
    let mut batch = Batch::begin(w.db(), w.actor(), w.org, R::Owner)
        .await
        .unwrap();
    let ignore = json!({ "transaction_id": second, "reason": "Private transfer" });
    let ignored = dispatch_in(&mut batch, "bank.ignore_transaction", ignore)
        .await
        .unwrap();
    assert_eq!(ignored["status"], "ignored");
    assert_eq!(ignored["ignore_reason"], "Private transfer");
    let refund = json!({ "transaction_id": third, "payment_ids": [] });
    let refund = dispatch_in(&mut batch, "bank.match_transaction", refund).await;
    assert_eq!(refund.unwrap_err().code(), "validation_failed");
    batch.commit().await.unwrap();
    let ignore = json!({ "transaction_id": third, "reason": "Duplicate booking" });
    let ignored = w.call("bank.ignore_transaction", ignore).await.unwrap();
    assert_eq!(ignored["status"], "ignored");
    let audit = w
        .scalar(
            "SELECT json_agg(json_build_array(command, outcome, actor_kind) ORDER BY id)::text \
             FROM audit_log WHERE command LIKE 'bank.%'",
        )
        .await;
    let row = |command: &str, outcome: &str| json!([command, outcome, "ai"]);
    assert_eq!(
        audit,
        json!([
            row("bank.match_transaction", "ok"),
            row("bank.match_transaction", "error"),
            row("bank.ignore_transaction", "denied"),
            row("bank.ignore_transaction", "ok"),
            row("bank.ignore_transaction", "ok"),
        ])
    );
    w.drop().await;
}

fn step(tool: &str, input: Value) -> ProposalStepInput {
    ProposalStepInput {
        tool: tool.into(),
        input,
    }
}

fn autonomous(tool: &str) -> ToolAutonomyInput {
    ToolAutonomyInput {
        tool: tool.into(),
        level: "autonomous".into(),
        max_amount: None,
        max_amount_per_day: None,
    }
}

#[tokio::test]
async fn e3_a_reconciling_proposal_waits_for_a_human_and_then_settles_the_invoice() {
    let w = World::new().await;
    let transaction = w.transaction(1, "150.00").await;
    let human = Actor {
        user_id: w.user,
        kind: ActorKind::Human,
    };
    let writes: Vec<&str> = registry()
        .iter()
        .filter(|spec| spec.effect == Effect::Write)
        .map(|spec| spec.name)
        .collect();
    let everything = UpdateAutonomy {
        expected_version: 0,
        deadline_days: 3,
        tools: writes.iter().map(|tool| autonomous(tool)).collect(),
    };
    let refused = execute(w.db(), human, w.org, R::Owner, everything).await;
    let refused = format!("{:?}", refused.unwrap_err());
    assert!(refused.contains("approval_required"));
    let allowed = UpdateAutonomy {
        expected_version: 0,
        deadline_days: 3,
        tools: registry()
            .iter()
            .filter(|spec| spec.auto_allowed)
            .map(|spec| autonomous(spec.name))
            .collect(),
    };
    execute(w.db(), human, w.org, R::Owner, allowed)
        .await
        .unwrap();
    let pay = json!({ "document_id": w.invoice, "amount": "150.00", "paid_on": "2026-01-15", "method": "bank_transfer", "reference": "BANKREF-1" });
    let link = json!({ "transaction_id": transaction, "payment_ids": [{ "$step": 0, "$pointer": "/id" }] });
    let create = CreateProposal {
        summary: "Reconcile one transaction".into(),
        steps: vec![
            step("payments.record", pay),
            step("bank.match_transaction", link),
        ],
        ..Default::default()
    };
    let proposal = execute(w.db(), human, w.org, R::Owner, create)
        .await
        .unwrap();
    let settled = settle(w.db(), w.user, w.org, R::Owner, proposal.id)
        .await
        .unwrap();
    assert_eq!(
        (settled.status.as_str(), settled.approval.as_str()),
        ("pending", "pending_review")
    );
    let open = w
        .scalar("SELECT to_json(status)::text FROM bank_transactions")
        .await;
    assert_eq!(open, json!("unmatched"));
    let applied = apply_proposal(
        w.db(),
        w.user,
        w.org,
        R::Owner,
        proposal.id,
        settled.version,
    )
    .await
    .unwrap();
    assert_eq!(applied.status, "applied");
    let matched = w
        .scalar("SELECT to_json(status)::text FROM bank_transactions")
        .await;
    assert_eq!(matched, json!("matched"));
    let summary = document_payments(w.db(), w.org, w.invoice).await.unwrap();
    assert_eq!(summary.summary.status, "settled");
    assert_eq!(summary.summary.outstanding, "0.00");
    let trail = w
        .scalar(
            "SELECT json_agg(json_build_array(command, proposal_id) ORDER BY id)::text \
             FROM audit_log WHERE command IN ('payments.record', 'bank.match_transaction')",
        )
        .await;
    assert_eq!(
        trail,
        json!([
            ["payments.record", proposal.id],
            ["bank.match_transaction", proposal.id],
        ])
    );
    w.drop().await;
}
