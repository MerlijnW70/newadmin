#![cfg(test)]

use commands::Batch;
use commands::batch::PERMISSION_DENIED;
use commands::{AuditEntry, list_recent};
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use serde_json::{Value, json};
use tools::{dispatch, dispatch_in};

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    user: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let mut orgs = Vec::new();
        for slug in ["alpha", "beta"] {
            let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
            let id = sqlx::query_scalar(sql).bind(slug).fetch_one(pool).await;
            orgs.push(TenantId::from_uuid(id.unwrap()));
        }
        let sql = "INSERT INTO users (email, display_name) VALUES ('ai@x.test', 'A') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            org: orgs[0],
            other: orgs[1],
            user: UserId::from_uuid(user),
            test_db,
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

    async fn call_in(&self, org: TenantId, role: R, name: &str, input: Value) -> AppResult<Value> {
        dispatch(self.db(), self.actor(), org, role, name, input).await
    }

    async fn call(&self, name: &str, input: Value) -> AppResult<Value> {
        self.call_in(self.org, R::Owner, name, input).await
    }

    async fn audit(&self) -> Vec<AuditEntry> {
        list_recent(self.db(), self.org, 200).await.unwrap()
    }

    async fn create_client(&self, name: &str) -> Value {
        let input = json!({ "input": { "kind": "company", "name": name } });
        self.call("clients.create", input).await.unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn code(result: AppResult<Value>) -> &'static str {
    result.unwrap_err().code().as_str()
}

#[tokio::test]
async fn clients_create_runs_as_ai_and_reads_find_the_client() {
    let w = World::new().await;
    let client = w.create_client("Fictional Bakery BV").await;
    assert_eq!(client["name"], "Fictional Bakery BV");
    assert_eq!(client["kind"], "company");
    assert_eq!(client["version"], 1);
    let id = client["id"].as_str().unwrap();
    let stored = clients::get_client(w.db(), w.org, id.parse().unwrap())
        .await
        .unwrap();
    assert_eq!(serde_json::to_value(&stored).unwrap(), client);
    let audit = w.audit().await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].actor_kind, "ai");
    assert_eq!(audit[0].command, "clients.create");
    assert_eq!(audit[0].outcome, "ok");
    assert_eq!(audit[0].actor_user_id, Some(w.user));
    let page = w
        .call("clients.list", json!({ "q": "bakery" }))
        .await
        .unwrap();
    assert_eq!(page, json!({ "clients": [client], "next_cursor": null }));
    let empty = w
        .call("clients.list", json!({ "q": "nothing" }))
        .await
        .unwrap();
    assert_eq!(empty["clients"], json!([]));
    let got = w.call("clients.get", json!({ "id": id })).await.unwrap();
    assert_eq!(got, client);
    assert_eq!(w.audit().await.len(), 1);
    w.drop().await;
}

#[tokio::test]
async fn documents_create_then_add_line_work_through_dispatch() {
    let w = World::new().await;
    let client = w.create_client("Fictional Studio").await;
    let header = json!({ "client_id": client["id"] });
    let input = json!({ "kind": "invoice", "header": header });
    let document = w.call("documents.create", input).await.unwrap();
    assert_eq!(document["kind"], "invoice");
    assert_eq!(document["status"], "draft");
    assert_eq!(document["lines"], json!([]));
    let line = json!({
        "description": "Consulting",
        "quantity": "2",
        "unit": "hour",
        "unit_price": "50.00",
        "vat": { "category": "S", "basis_points": 2100 },
    });
    let input =
        json!({ "id": document["id"], "expected_version": document["version"], "line": line });
    let added = w.call("documents.add_line", input).await.unwrap();
    assert_eq!(added["lines"][0]["description"], "Consulting");
    assert_eq!(added["totals"]["lines_net"], "100.00");
    assert_eq!(added["version"], 2);
    let got = w
        .call("documents.get", json!({ "id": document["id"] }))
        .await;
    assert_eq!(got.unwrap(), added);
    let list = w.call("documents.list", json!({ "kind": "invoice" })).await;
    let list = list.unwrap();
    assert_eq!(list["documents"][0]["id"], document["id"]);
    assert_eq!(list["documents"].as_array().unwrap().len(), 1);
    let quotes = w.call("documents.list", json!({ "kind": "quote" })).await;
    assert_eq!(quotes.unwrap()["documents"], json!([]));
    let commands: Vec<String> = w.audit().await.into_iter().map(|e| e.command).collect();
    assert_eq!(
        commands,
        ["documents.add_line", "documents.create", "clients.create"]
    );
    w.drop().await;
}

#[tokio::test]
async fn unknown_tools_and_bad_input_are_bad_requests_without_audit() {
    let w = World::new().await;
    let unknown = w.call("members.invite", json!({})).await.unwrap_err();
    assert_eq!(unknown.code(), "unknown_tool");
    assert_eq!(unknown.status_code(), 400);
    assert!(
        matches!(&unknown, AppError::BadRequest { message, .. } if message.contains("members.invite"))
    );
    let missing = w.call("clients.create", json!({})).await.unwrap_err();
    assert_eq!(missing.code(), "invalid_tool_input");
    assert_eq!(missing.status_code(), 400);
    assert!(
        matches!(&missing, AppError::BadRequest { message, .. } if message.contains("missing field `input`"))
    );
    let read = w.call("clients.get", json!({ "id": "not a uuid" })).await;
    assert_eq!(code(read), "invalid_tool_input");
    assert_eq!(w.audit().await, Vec::new());
    w.drop().await;
}

#[tokio::test]
async fn read_only_is_denied_writes_but_may_read() {
    let w = World::new().await;
    let client = w.create_client("Fictional Garage").await;
    let input = json!({ "input": { "kind": "person", "name": "Nobody" } });
    let denied = w.call_in(w.org, R::ReadOnly, "clients.create", input).await;
    let denied = denied.unwrap_err();
    assert_eq!(
        denied,
        AppError::Denied {
            code: PERMISSION_DENIED
        }
    );
    let audit = w.audit().await;
    assert_eq!(audit.len(), 2);
    assert_eq!(audit[0].outcome, "denied");
    assert_eq!(audit[0].command, "clients.create");
    assert_eq!(audit[0].actor_kind, "ai");
    let page = w
        .call_in(w.org, R::ReadOnly, "clients.list", json!({}))
        .await;
    assert_eq!(page.unwrap()["clients"], json!([client]));
    let id = json!({ "id": client["id"] });
    let got = w.call_in(w.org, R::ReadOnly, "clients.get", id).await;
    assert_eq!(got.unwrap(), client);
    assert_eq!(w.audit().await.len(), 2);
    w.drop().await;
}

#[tokio::test]
async fn another_tenants_client_is_not_found() {
    let w = World::new().await;
    let client = w.create_client("Fictional Florist").await;
    let id = json!({ "id": client["id"] });
    let other = w.call_in(w.other, R::Owner, "clients.get", id).await;
    assert_eq!(other, Err(AppError::NotFound));
    let page = w
        .call_in(w.other, R::Owner, "clients.list", json!({}))
        .await;
    assert_eq!(page.unwrap()["clients"], json!([]));
    w.drop().await;
}

#[tokio::test]
async fn e3_a_failing_write_records_an_error_row_for_the_ai() {
    let w = World::new().await;
    let client = w.create_client("Fictional Plumber").await;
    let input = json!({
        "id": client["id"],
        "expected_version": 7,
        "input": { "kind": "company", "name": "Renamed" },
    });
    let stale = w.call("clients.update", input).await;
    assert_eq!(code(stale), "stale_version");
    let audit = w.audit().await;
    assert_eq!(audit.len(), 2);
    assert_eq!(audit[0].command, "clients.update");
    assert_eq!(audit[0].outcome, "error");
    assert_eq!(audit[0].error_code.as_deref(), Some("stale_version"));
    assert_eq!(audit[0].actor_kind, "ai");
    assert_eq!(audit[0].actor_user_id, Some(w.user));
    w.drop().await;
}

#[tokio::test]
async fn dispatch_in_runs_writes_in_the_batch_and_refuses_reads() {
    let w = World::new().await;
    let mut batch = Batch::begin(w.db(), w.actor(), w.org, R::Owner)
        .await
        .unwrap();
    let input = json!({ "input": { "kind": "company", "name": "Fictional Mill" } });
    let client = dispatch_in(&mut batch, "clients.create", input)
        .await
        .unwrap();
    assert_eq!(client["name"], "Fictional Mill");
    let read = dispatch_in(&mut batch, "clients.get", json!({ "id": client["id"] })).await;
    let read = read.unwrap_err();
    assert_eq!(read.code(), "write_tool_required");
    assert_eq!(read.status_code(), 400);
    assert!(
        matches!(&read, AppError::BadRequest { message, .. } if message.contains("clients.get"))
    );
    let list = dispatch_in(&mut batch, "documents.list", json!({})).await;
    assert_eq!(code(list), "write_tool_required");
    let unknown = dispatch_in(&mut batch, "members.invite", json!({})).await;
    assert_eq!(code(unknown), "unknown_tool");
    let bad = dispatch_in(&mut batch, "clients.create", json!({})).await;
    assert_eq!(code(bad), "invalid_tool_input");
    assert!(w.audit().await.is_empty());
    batch.commit().await.unwrap();
    let audit = w.audit().await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].command, "clients.create");
    assert_eq!(audit[0].actor_kind, "ai");
    let id = client["id"].as_str().unwrap().parse().unwrap();
    let stored = clients::get_client(w.db(), w.org, id).await.unwrap();
    assert_eq!(serde_json::to_value(&stored).unwrap(), client);
    w.drop().await;
}

async fn issued_invoice(w: &World, client: &Value) -> Value {
    let mut tx = w.db().pool().begin().await.unwrap();
    let sql = "INSERT INTO documents (organization_id, kind, client_id, locale, due_date) \
               VALUES ($1, 'invoice', $2::uuid, 'nl', DATE '2026-01-19') RETURNING id::text";
    let query = sqlx::query_scalar(sql)
        .bind(w.org.as_uuid())
        .bind(client["id"].as_str().unwrap());
    let id: String = query.fetch_one(&mut *tx).await.unwrap();
    let sql = "INSERT INTO document_lines (organization_id, document_id, position, description, \
               quantity, unit, unit_price, vat_category, vat_basis_points) \
               VALUES ($1, $2::uuid, 1, 'Fictional repair', 1, 'piece', 100, 'S', 2100)";
    let query = sqlx::query(sql).bind(w.org.as_uuid()).bind(&id);
    query.execute(&mut *tx).await.unwrap();
    let uuid = sqlx::types::Uuid::parse_str(&id).unwrap();
    let frozen = documents::freeze(&mut tx, uuid).await.unwrap();
    let sql = "UPDATE documents SET status = 'issued', number = 'F-2026-0001', \
               issue_date = DATE '2026-01-05', seller = '{}'::jsonb, buyer = '{}'::jsonb, \
               frozen_totals = $2 WHERE id = $1::uuid";
    let query = sqlx::query(sql).bind(&id).bind(frozen);
    query.execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    json!(id)
}

#[tokio::test]
async fn payments_record_runs_as_ai_and_the_payment_reads_find_it() {
    let w = World::new().await;
    let client = w.create_client("Fictional Payer BV").await;
    let invoice = issued_invoice(&w, &client).await;
    let input = json!({
        "document_id": invoice,
        "amount": "21.00",
        "paid_on": "2026-01-10",
        "method": "cash",
    });
    let payment = w.call("payments.record", input).await.unwrap();
    assert_eq!(payment["amount"], "21.00");
    assert_eq!(payment["document_id"], invoice);
    assert_eq!(payment["voided"], false);
    let audit = w.audit().await;
    assert_eq!(audit.len(), 2);
    assert_eq!(audit[0].command, "payments.record");
    assert_eq!(audit[0].outcome, "ok");
    assert_eq!(audit[0].actor_kind, "ai");
    assert_eq!(audit[0].actor_user_id, Some(w.user));
    let listed = w.call("payments.list", json!({ "id": invoice })).await;
    let listed = listed.unwrap();
    assert_eq!(listed["payments"], json!([payment]));
    assert_eq!(listed["summary"]["outstanding"], "100.00");
    assert_eq!(listed["summary"]["status"], "partial");
    let page = w.call("receivables.list", json!({})).await.unwrap();
    assert_eq!(page["count"], 1);
    assert_eq!(page["items"][0]["document_id"], invoice);
    assert_eq!(page["items"][0]["client_name"], "Fictional Payer BV");
    assert_eq!(page["items"][0]["overdue"], true);
    assert_eq!(page["total_overdue"], "100.00");
    let reader = w.call_in(
        w.org,
        R::ReadOnly,
        "receivables.list",
        json!({ "status": "settled" }),
    );
    assert_eq!(reader.await.unwrap()["count"], 0);
    let bad = w
        .call("receivables.list", json!({ "status": "late" }))
        .await;
    assert_eq!(code(bad), "invalid_status");
    let voided = w.call(
        "payments.void",
        json!({ "id": payment["id"], "reason": "Typo" }),
    );
    assert_eq!(voided.await.unwrap()["voided"], true);
    let input =
        json!({ "document_id": invoice, "amount": "1", "paid_on": "2026-01-10", "method": "cash" });
    let denied = w
        .call_in(w.org, R::ReadOnly, "payments.record", input)
        .await;
    assert_eq!(code(denied), "permission_denied");
    w.drop().await;
}
