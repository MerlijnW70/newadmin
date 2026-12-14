#![cfg(test)]

use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use config::{AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const NO: Value = Value::Null;
const RECEIVABLES: &str = "/api/v1/receivables";

fn app(db: &Db) -> Router {
    let settings = Settings::from_lookup(&|_| None).unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    build_router(AppState::new(identity, settings, Some(db.clone())))
}

struct Reply {
    status: u16,
    set_cookies: Vec<String>,
    body: Value,
    text: String,
}

impl Reply {
    fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let found = self.set_cookies.iter().find(|c| c.starts_with(&prefix));
        let rest = found.unwrap().get(prefix.len()..).unwrap();
        rest.split(';').next().unwrap().to_string()
    }

    fn ok(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.text);
        &self.body
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.text);
        assert_eq!(self.body["error"]["code"], code, "{}", self.text);
    }
}

struct Session {
    app: Router,
    cookie: String,
    csrf: String,
    org: String,
}

impl Session {
    async fn register(app: &Router, email: &str, organization: &str) -> Session {
        let body = json!({
            "email": email,
            "password": "correct horse battery",
            "display_name": "Ann",
            "organization_name": organization,
        });
        let reply = send(app, "POST", "/api/v1/auth/register", "", "", body).await;
        assert_eq!(reply.status, 201, "{}", reply.text);
        Session {
            app: app.clone(),
            cookie: format!("session={}", reply.cookie("session")),
            csrf: reply.cookie("csrf"),
            org: reply.body["active_organization_id"]
                .as_str()
                .unwrap()
                .to_string(),
        }
    }

    fn signed_out(&self) -> Session {
        Session {
            app: self.app.clone(),
            cookie: String::new(),
            csrf: String::new(),
            org: self.org.clone(),
        }
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        send(&self.app, method, uri, &self.cookie, &self.csrf, body).await
    }
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    cookie: &str,
    csrf: &str,
    body: Value,
) -> Reply {
    let mut builder = Request::builder().method(method).uri(uri);
    if !cookie.is_empty() {
        builder = builder.header(header::COOKIE, cookie);
    }
    if !csrf.is_empty() {
        builder = builder.header("x-csrf-token", csrf);
    }
    let request = if body.is_null() {
        builder.body(Body::empty()).unwrap()
    } else {
        let builder = builder.header(header::CONTENT_TYPE, "application/json");
        builder.body(Body::from(body.to_string())).unwrap()
    };
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let set_cookies = response.headers().get_all(header::SET_COOKIE).iter();
    let set_cookies = set_cookies
        .map(|v| v.to_str().unwrap().to_string())
        .collect();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    Reply {
        status,
        set_cookies,
        body,
        text,
    }
}

async fn document(db: &Db, org: &str, kind: &str, status: &str) -> String {
    let mut tx = db.pool().begin().await.unwrap();
    let sql = "WITH client AS (INSERT INTO clients (organization_id, kind, name) \
               VALUES ($1::uuid, 'company', 'Fictional Buyer BV') RETURNING id) \
               INSERT INTO documents (organization_id, kind, client_id, locale, due_date) \
               SELECT $1::uuid, $2, id, 'nl', DATE '2026-01-19' FROM client RETURNING id::text";
    let query = sqlx::query_scalar(sql).bind(org).bind(kind);
    let id: String = query.fetch_one(&mut *tx).await.unwrap();
    let sql = "INSERT INTO document_lines (organization_id, document_id, position, description, \
               quantity, unit, unit_price, vat_category, vat_basis_points) \
               VALUES ($1::uuid, $2::uuid, 1, 'Fictional design', 1, 'piece', 100, 'S', 2100)";
    let query = sqlx::query(sql).bind(org).bind(&id);
    query.execute(&mut *tx).await.unwrap();
    if status != "draft" {
        let uuid = sqlx::types::Uuid::parse_str(&id).unwrap();
        let frozen = documents::freeze(&mut tx, uuid).await.unwrap();
        let sql = "UPDATE documents SET status = $2, number = 'F-2026-0001', \
                   issue_date = DATE '2026-01-05', seller = '{}'::jsonb, buyer = '{}'::jsonb, \
                   frozen_totals = $3 WHERE id = $1::uuid";
        let query = sqlx::query(sql).bind(&id).bind(status).bind(frozen);
        query.execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    id
}

fn payments_of(id: &str) -> String {
    format!("/api/v1/documents/{id}/payments")
}

fn void_of(id: &Value) -> String {
    format!("/api/v1/payments/{}/void", id.as_str().unwrap())
}

fn payment(amount: &str) -> Value {
    json!({ "amount": amount, "paid_on": "2026-01-10", "method": "bank_transfer" })
}

#[tokio::test]
async fn every_route_succeeds_with_its_status() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let ann = Session::register(&app, "ann@example.com", "Fictional Works").await;
    let invoice = document(db, &ann.org, "invoice", "issued").await;
    let mut body = payment("21.00");
    body["reference"] = json!(" RF-0001 ");
    let reply = ann.go("POST", &payments_of(&invoice), body).await;
    let recorded = reply.ok(201).clone();
    assert_eq!(recorded["amount"], "21.00");
    assert_eq!(recorded["reference"], "RF-0001");
    assert_eq!(recorded["document_id"], invoice.as_str());
    let reply = ann.go("GET", &payments_of(&invoice), NO).await;
    let listed = reply.ok(200);
    assert_eq!(listed["payments"], json!([recorded]));
    assert_eq!(listed["summary"]["outstanding"], "100.00");
    assert_eq!(listed["summary"]["status"], "partial");
    let reply = ann.go("GET", RECEIVABLES, NO).await;
    let page = reply.ok(200);
    assert_eq!(page["count"], 1);
    assert_eq!(page["items"][0]["number"], "F-2026-0001");
    assert_eq!(page["total_outstanding"], "100.00");
    let uri = format!("{RECEIVABLES}?status=partial&limit=1&offset=0");
    assert_eq!(ann.go("GET", &uri, NO).await.ok(200)["count"], 1);
    let uri = format!("{RECEIVABLES}?status=settled&client_id={}", invoice);
    assert_eq!(ann.go("GET", &uri, NO).await.ok(200)["count"], 0);
    let reason = json!({ "reason": "Booked on the wrong invoice" });
    let reply = ann.go("POST", &void_of(&recorded["id"]), reason).await;
    let voided = reply.ok(200);
    assert_eq!(voided["voided"], true);
    assert_eq!(voided["void_reason"], "Booked on the wrong invoice");
    let reply = ann.go("GET", RECEIVABLES, NO).await;
    assert_eq!(reply.ok(200)["items"][0]["status"], "open");
    let again = json!({ "reason": "Again" });
    let reply = ann.go("POST", &void_of(&recorded["id"]), again).await;
    reply.fails(409, "payment_voided");
    let reply = ann
        .go("GET", &format!("{RECEIVABLES}?status=late"), NO)
        .await;
    reply.fails(400, "invalid_status");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn signed_out_requests_are_unauthorized() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let ann = Session::register(&app, "ann@example.com", "Fictional Works").await;
    let invoice = document(db, &ann.org, "invoice", "issued").await;
    let id = json!(invoice);
    let out = ann.signed_out();
    let reply = out
        .go("POST", &payments_of(&invoice), payment("1.00"))
        .await;
    reply.fails(401, "unauthorized");
    out.go("GET", &payments_of(&invoice), NO)
        .await
        .fails(401, "unauthorized");
    let reason = json!({ "reason": "Gone" });
    out.go("POST", &void_of(&id), reason)
        .await
        .fails(401, "unauthorized");
    out.go("GET", RECEIVABLES, NO)
        .await
        .fails(401, "unauthorized");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn another_tenants_invoice_and_payment_are_not_found() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let ann = Session::register(&app, "ann@example.com", "Fictional Works").await;
    let bob = Session::register(&app, "bob@example.com", "Fictional Rivals").await;
    let invoice = document(db, &ann.org, "invoice", "issued").await;
    let reply = ann
        .go("POST", &payments_of(&invoice), payment("5.00"))
        .await;
    let recorded = reply.ok(201).clone();
    let reply = bob
        .go("POST", &payments_of(&invoice), payment("5.00"))
        .await;
    reply.fails(404, "not_found");
    bob.go("GET", &payments_of(&invoice), NO)
        .await
        .fails(404, "not_found");
    let reason = json!({ "reason": "Not mine" });
    bob.go("POST", &void_of(&recorded["id"]), reason)
        .await
        .fails(404, "not_found");
    let page = bob.go("GET", RECEIVABLES, NO).await;
    assert_eq!(page.ok(200)["items"], json!([]));
    let unknown = payments_of("00000000-0000-0000-0000-000000000009");
    ann.go("GET", &unknown, NO).await.fails(404, "not_found");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn quotes_and_draft_invoices_are_not_payable() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let ann = Session::register(&app, "ann@example.com", "Fictional Works").await;
    for (kind, status) in [("quote", "sent"), ("quote", "draft"), ("invoice", "draft")] {
        let id = document(db, &ann.org, kind, status).await;
        let reply = ann.go("POST", &payments_of(&id), payment("1.00")).await;
        reply.fails(409, "not_payable_document");
        ann.go("GET", &payments_of(&id), NO)
            .await
            .fails(404, "not_found");
    }
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn invalid_fields_are_unprocessable() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let ann = Session::register(&app, "ann@example.com", "Fictional Works").await;
    let invoice = document(db, &ann.org, "invoice", "issued").await;
    let body = json!({
        "amount": "1.001",
        "paid_on": "1999-12-31",
        "method": "cheque",
        "reference": "r".repeat(141),
        "note": "n".repeat(501),
    });
    let reply = ann.go("POST", &payments_of(&invoice), body).await;
    reply.fails(422, "validation_failed");
    let found: Vec<(&str, &str)> = reply.body["error"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["field"].as_str().unwrap(), f["code"].as_str().unwrap()))
        .collect();
    assert_eq!(
        found,
        [
            ("amount", "invalid_amount"),
            ("paid_on", "invalid_date"),
            ("method", "invalid_method"),
            ("reference", "invalid_length"),
            ("note", "invalid_length"),
        ]
    );
    let reply = ann
        .go("POST", &payments_of(&invoice), payment("5.00"))
        .await;
    let recorded = reply.ok(201).clone();
    let reason = json!({ "reason": "  " });
    let reply = ann.go("POST", &void_of(&recorded["id"]), reason).await;
    reply.fails(422, "validation_failed");
    assert_eq!(reply.body["error"]["fields"][0]["field"], "reason");
    assert_eq!(reply.body["error"]["fields"][0]["code"], "invalid_length");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_payment_matched_to_a_bank_transaction_cannot_be_voided() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let ann = Session::register(&app, "ann@example.com", "Fictional Works").await;
    let invoice = document(db, &ann.org, "invoice", "issued").await;
    let reply = ann
        .go("POST", &payments_of(&invoice), payment("121.00"))
        .await;
    let recorded = reply.ok(201).clone();
    let sql = "WITH statement AS (INSERT INTO bank_statements (organization_id, account_iban, \
               statement_ref, file_sha256, imported_by) SELECT $1::uuid, 'BE68539007547034', \
               'S-1', repeat('b', 64), id FROM users RETURNING id, imported_by), \
               tx AS (INSERT INTO bank_transactions (organization_id, statement_id, position, \
               booking_date, amount, status, decided_by, decided_at) SELECT $1::uuid, id, 1, \
               DATE '2026-01-10', 121.00, 'matched', imported_by, now() FROM statement \
               RETURNING id) \
               INSERT INTO bank_matches (transaction_id, payment_id, organization_id) \
               SELECT id, $2::uuid, $1::uuid FROM tx";
    let query = sqlx::query(sql)
        .bind(&ann.org)
        .bind(recorded["id"].as_str().unwrap());
    query.execute(db.pool()).await.unwrap();
    let reason = json!({ "reason": "Booked on the wrong invoice" });
    let reply = ann.go("POST", &void_of(&recorded["id"]), reason).await;
    reply.fails(409, "payment_linked");
    let reply = ann.go("GET", &payments_of(&invoice), NO).await;
    assert_eq!(reply.ok(200)["payments"][0]["voided"], false);
    test_db.drop_db().await.unwrap();
}
