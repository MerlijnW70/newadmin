#![cfg(test)]

use std::time::Duration;

use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderValue, Request, header};
use config::{AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::time::timeout;
use tower::ServiceExt;

const NO: Value = Value::Null;
const WAIT: Duration = Duration::from_secs(20);

struct Reply {
    status: u16,
    replayed: Option<String>,
    content_type: Option<String>,
    cookies: Vec<String>,
    body: Value,
    text: String,
}

impl Reply {
    fn ok(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.text);
        assert_eq!(self.replayed, None);
        &self.body
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.text);
        assert_eq!(self.body["error"]["code"], code, "{}", self.text);
        assert_eq!(self.replayed, None);
    }

    fn replays(&self, first: &Reply) {
        assert_eq!(self.replayed.as_deref(), Some("true"));
        assert_eq!(
            (self.status, &self.content_type, &self.text),
            (first.status, &first.content_type, &first.text)
        );
    }

    fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let found = self.cookies.iter().find(|c| c.starts_with(&prefix));
        let rest = &found.unwrap()[prefix.len()..];
        rest.split(';').next().unwrap().to_string()
    }
}

async fn send(app: &Router, request: Request<Body>) -> Reply {
    let (parts, body) = app.clone().oneshot(request).await.unwrap().into_parts();
    let text_of = |name: &str| {
        let value = parts.headers.get(name);
        value.map(|v| v.to_str().unwrap().to_string())
    };
    let replayed = text_of("idempotent-replayed");
    let content_type = text_of("content-type");
    let cookies = parts.headers.get_all(header::SET_COOKIE).iter();
    let cookies = cookies.map(|v| v.to_str().unwrap().to_string()).collect();
    let status = parts.status.as_u16();
    let bytes = body.collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    Reply {
        status,
        replayed,
        content_type,
        cookies,
        body,
        text,
    }
}

#[derive(Clone)]
struct User {
    app: Router,
    cookie: String,
    csrf: String,
    org: String,
}

impl User {
    async fn register(app: &Router, email: &str, organization: &str) -> User {
        let body = json!({
            "email": email,
            "password": "correct horse battery",
            "display_name": "Ann",
            "organization_name": organization,
        });
        let path = "/api/v1/auth/register";
        let request = User::signed_in_as(app).request("POST", path, None, &body.to_string());
        User::signed_in(app, &send(app, request).await)
    }

    fn signed_in_as(app: &Router) -> User {
        User {
            app: app.clone(),
            cookie: String::new(),
            csrf: String::new(),
            org: String::new(),
        }
    }

    fn signed_in(app: &Router, reply: &Reply) -> User {
        assert!(reply.status < 300, "{}", reply.text);
        User {
            app: app.clone(),
            cookie: format!("session={}", reply.cookie("session")),
            csrf: reply.cookie("csrf"),
            org: reply.body["active_organization_id"]
                .as_str()
                .unwrap()
                .to_string(),
        }
    }

    async fn switch(&self, org: &str) -> User {
        let body = json!({ "organization_id": org });
        let reply = self
            .go("POST", "/api/v1/auth/switch-organization", None, body)
            .await;
        User::signed_in(&self.app, &reply)
    }

    fn request(&self, method: &str, uri: &str, key: Option<&[u8]>, body: &str) -> Request<Body> {
        let mut builder = Request::builder().method(method).uri(uri);
        if !self.cookie.is_empty() {
            builder = builder.header(header::COOKIE, &self.cookie);
            builder = builder.header("x-csrf-token", &self.csrf);
        }
        if let Some(key) = key {
            builder = builder.header("idempotency-key", HeaderValue::from_bytes(key).unwrap());
        }
        let builder = builder.header(header::CONTENT_TYPE, "application/json");
        builder.body(Body::from(body.to_string())).unwrap()
    }

    async fn go(&self, method: &str, uri: &str, key: Option<&str>, body: Value) -> Reply {
        let request = self.request(method, uri, key.map(str::as_bytes), &body.to_string());
        send(&self.app, request).await
    }
}

async fn invoice(db: &Db, org: &str, issued: bool) -> String {
    let sql = "WITH client AS (INSERT INTO clients (organization_id, kind, name) \
               VALUES ($1::uuid, 'company', 'Fictional Buyer BV') RETURNING id), \
               doc AS (INSERT INTO documents (organization_id, kind, client_id, locale, due_date) \
               SELECT $1::uuid, 'invoice', id, 'nl', DATE '2026-01-19' FROM client RETURNING id), \
               line AS (INSERT INTO document_lines (organization_id, document_id, position, \
               description, quantity, unit, unit_price, vat_category, vat_basis_points) \
               SELECT $1::uuid, id, 1, 'Fictional design', 1, 'piece', 100, 'S', 2100 FROM doc) \
               SELECT id::text FROM doc";
    let id: String = sqlx::query_scalar(sql)
        .bind(org)
        .fetch_one(db.pool())
        .await
        .unwrap();
    let sql = "UPDATE documents SET status = 'issued', number = 'F-2026-0001', \
               issue_date = DATE '2026-01-05', seller = '{}'::jsonb, buyer = '{}'::jsonb \
               WHERE id = $1::uuid AND $2";
    let query = sqlx::query(sql).bind(&id).bind(issued);
    query.execute(db.pool()).await.unwrap();
    id
}

fn payment(amount: &str) -> Value {
    json!({ "amount": amount, "paid_on": "2026-01-10", "method": "bank_transfer" })
}

struct World {
    test_db: TestDb,
    ann: User,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let settings = Settings::from_lookup(&|_| None).unwrap();
        let identity = AppIdentity {
            name: "Test App".into(),
            slug: "test-app".into(),
        };
        let state = AppState::new(identity, settings, Some(test_db.db().clone()));
        let app = build_router(state);
        let ann = User::register(&app, "ann@example.com", "Fictional Works").await;
        World { test_db, ann }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn payable(&self) -> String {
        let id = invoice(self.db(), &self.ann.org, true).await;
        format!("/api/v1/documents/{id}/payments")
    }

    async fn pay(&self, uri: &str, key: Option<&str>, amount: &str) -> Reply {
        self.ann.go("POST", uri, key, payment(amount)).await
    }

    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    async fn payments(&self) -> i64 {
        self.count("SELECT count(*) FROM payments").await
    }

    async fn keys(&self) -> i64 {
        self.count("SELECT count(*) FROM idempotency_keys").await
    }

    async fn audit_id(&self, command: &str) -> i64 {
        let sql = "SELECT max(id) FROM audit_log WHERE command = $1 AND outcome = 'ok'";
        let query = sqlx::query_scalar(sql).bind(command);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn system(&self, sql: &str, key: &str) {
        let query = sqlx::query(sql).bind(key);
        query.execute(self.db().pool()).await.unwrap();
    }

    async fn completed(&self, key: &str, command: &str, status: i32) {
        let sql = "SELECT status, effect_committed_at IS NOT NULL, audit_id, response_status \
                   FROM idempotency_keys WHERE key = $1";
        let query = sqlx::query_as(sql).bind(key);
        let row: (String, bool, Option<i64>, Option<i32>) =
            query.fetch_one(self.db().pool()).await.unwrap();
        let audit_id = Some(self.audit_id(command).await);
        assert_eq!(row, ("completed".to_string(), true, audit_id, Some(status)));
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

#[tokio::test]
async fn r7_payments_record_replays_with_one_effect() {
    let w = World::new().await;
    let uri = w.payable().await;
    let first = w.pay(&uri, Some("pay-1"), "21.00").await;
    first.ok(201);
    assert_eq!(first.content_type.as_deref(), Some("application/json"));
    w.pay(&uri, Some("pay-1"), "21.00").await.replays(&first);
    let other = w.pay(&uri, Some("pay-1"), "22.00").await;
    other.fails(422, "idempotency_key_reused");
    let moved = format!("{uri}?note=x");
    let moved = w.pay(&moved, Some("pay-1"), "21.00").await;
    moved.fails(422, "idempotency_key_reused");
    assert_eq!(w.payments().await, 1);
    w.completed("pay-1", "payments.record", 201).await;
    w.drop().await;
}

#[tokio::test]
async fn r7_documents_issue_replays_with_one_effect_and_stored_errors() {
    let w = World::new().await;
    let ann = &w.ann;
    let profile = json!({ "version": 1, "profile": {
        "legal_name": "Fictional Seller BV",
        "address": { "street": "Teststraat 1", "postal_code": "1234 AB", "city": "Teststad" },
        "vat_number": "NL123456789B01",
        "coc_number": "12345678",
        "iban": "NL91ABNA0417164300",
    }});
    let saved = ann.go("PUT", "/api/v1/organization/profile", None, profile);
    saved.await.ok(200);
    let id = invoice(w.db(), &ann.org, false).await;
    let uri = format!("/api/v1/documents/{id}");
    let version = ann.go("GET", &uri, None, NO).await.ok(200)["version"].clone();
    let body = json!({ "version": version, "issue_date": "2026-03-02" });
    let issue = format!("{uri}/issue");
    let first = ann.go("POST", &issue, Some("issue-1"), body.clone()).await;
    assert_eq!(first.ok(200)["number"], "F-2026-0001");
    let again = ann.go("POST", &issue, Some("issue-1"), body.clone()).await;
    again.replays(&first);
    let late = ann.go("POST", &issue, Some("issue-2"), body.clone()).await;
    assert_eq!(late.status, 409, "{}", late.text);
    ann.go("POST", &issue, Some("issue-2"), body)
        .await
        .replays(&late);
    let issued = "SELECT count(*) FROM audit_log WHERE command = 'documents.issue' \
                  AND outcome = 'ok'";
    assert_eq!(w.count(issued).await, 1);
    assert_eq!(w.keys().await, 2);
    w.completed("issue-1", "documents.issue", 200).await;
    let draft = invoice(w.db(), &ann.org, false).await;
    let sql = "SELECT id::text FROM document_lines WHERE document_id = $1::uuid";
    let query = sqlx::query_scalar(sql).bind(&draft);
    let line: String = query.fetch_one(w.db().pool()).await.unwrap();
    let remove = format!("/api/v1/documents/{draft}/lines/{line}?version=1");
    let removed = ann.go("DELETE", &remove, Some("delete-1"), NO).await;
    assert_eq!(removed.ok(200)["lines"], json!([]));
    let again = ann.go("DELETE", &remove, Some("delete-1"), NO).await;
    again.replays(&removed);
    let stale = remove.replace("=1", "=2");
    let stale = ann.go("DELETE", &stale, Some("delete-1"), NO).await;
    stale.fails(422, "idempotency_key_reused");
    let missing = remove.replace(&draft, "00000000-0000-0000-0000-000000000009");
    let absent = ann.go("DELETE", &missing, Some("missing"), NO).await;
    absent.fails(404, "not_found");
    let again = ann.go("DELETE", &missing, Some("missing"), NO).await;
    again.replays(&absent);
    w.drop().await;
}

#[tokio::test]
async fn r7_e1_a_parallel_duplicate_is_in_progress_and_the_retry_replays() {
    let w = World::new().await;
    let uri = w.payable().await;
    let mut lock = w.db().pool().begin().await.unwrap();
    let sql = "SELECT id FROM documents FOR UPDATE";
    sqlx::query(sql).execute(&mut *lock).await.unwrap();
    let body = payment("5.00").to_string();
    let request = w.ann.request("POST", &uri, Some(b"slow"), &body);
    let app = w.ann.app.clone();
    let mut slow = tokio::spawn(async move { send(&app, request).await });
    let gave_up = timeout(Duration::from_millis(300), &mut slow).await;
    assert!(gave_up.is_err());
    assert_eq!(w.keys().await, 1);
    let duplicate = w.pay(&uri, Some("slow"), "5.00").await;
    duplicate.fails(409, "idempotency_in_progress");
    let other = w.pay(&uri, Some("slow"), "6.00").await;
    other.fails(422, "idempotency_key_reused");
    lock.commit().await.unwrap();
    let first = timeout(WAIT, slow).await.unwrap().unwrap();
    first.ok(201);
    w.pay(&uri, Some("slow"), "5.00").await.replays(&first);
    assert_eq!(w.payments().await, 1);
    w.drop().await;
}

#[tokio::test]
async fn r7_invalid_and_unsupported_keys_are_refused() {
    let w = World::new().await;
    let (ann, uri) = (&w.ann, w.payable().await);
    let body = payment("1.00").to_string();
    let long = "k".repeat(256);
    let invalid = [
        &b""[..],
        b"two words",
        b"tab\tkey",
        &[0xC3, 0xA9],
        long.as_bytes(),
    ];
    for key in invalid {
        let reply = send(&ann.app, ann.request("POST", &uri, Some(key), &body)).await;
        reply.fails(400, "idempotency_key_invalid");
    }
    w.pay(&uri, Some(&"~".repeat(255)), "1.00").await.ok(201);
    w.pay(&uri, Some("!"), "1.00").await.ok(201);
    let unsupported = [
        ("POST", "/api/v1/auth/login"),
        ("POST", "/api/v1/auth/logout"),
        ("POST", "/api/v1/auth/passkey/start"),
        ("POST", "/api/v1/account/reauth"),
        ("POST", "/api/v1/account/reauth/passkey/start"),
        ("POST", "/api/v1/account/passkeys/register/finish"),
        ("PUT", "/api/v1/account/password"),
        ("PUT", "/api/v1/account/locale"),
        ("POST", "/api/v1/account/mfa/totp"),
        ("PATCH", "/api/v1/account/passkeys/none"),
        ("DELETE", "/api/v1/account/sessions/none"),
        ("POST", "/api/v1/invitations/accept"),
    ];
    for (method, path) in unsupported {
        let reply = ann.go(method, path, Some("auth-1"), json!({})).await;
        reply.fails(400, "idempotency_not_supported");
    }
    let out = User {
        cookie: String::new(),
        ..ann.clone()
    };
    for key in ["out-1", ""] {
        let reply = out.go("POST", &uri, Some(key), payment("1.00")).await;
        reply.fails(401, "unauthorized");
    }
    let forged = User {
        csrf: "forged".into(),
        ..ann.clone()
    };
    let reply = forged.go("POST", &uri, Some("csrf-1"), payment("1.00"));
    reply.await.fails(403, "csrf_failed");
    ann.go("GET", &uri, Some(" "), NO).await.ok(200);
    let oversized = format!("\"{}\"", "x".repeat(1_048_576));
    let request = ann.request("POST", &uri, Some(b"big"), &oversized);
    send(&ann.app, request)
        .await
        .fails(413, "payload_too_large");
    assert_eq!(w.keys().await, 2);
    assert_eq!(w.payments().await, 2);
    w.drop().await;
}

#[tokio::test]
async fn r7_without_a_header_requests_behave_as_today() {
    let w = World::new().await;
    let uri = w.payable().await;
    let first = w.pay(&uri, None, "1.00").await;
    let second = w.pay(&uri, None, "1.00").await;
    assert_ne!(first.ok(201)["id"], second.ok(201)["id"]);
    assert_eq!(w.payments().await, 2);
    assert_eq!(w.keys().await, 0);
    w.drop().await;
}

#[tokio::test]
async fn r7_e4_keys_are_scoped_per_user_and_per_tenant() {
    let w = World::new().await;
    let bob = User::register(&w.ann.app, "bob@example.com", "Fictional Rivals").await;
    let join = "INSERT INTO memberships (organization_id, user_id, role) \
                SELECT $1::uuid, user_id, 'admin' FROM memberships \
                WHERE organization_id = $2::uuid";
    let query = sqlx::query(join).bind(&w.ann.org).bind(&bob.org);
    query.execute(w.db().pool()).await.unwrap();
    let bob_at_ann = bob.switch(&w.ann.org).await;
    let uri = w.payable().await;
    let by_ann = w.pay(&uri, Some("shared"), "2.00").await;
    let by_bob = bob_at_ann.go("POST", &uri, Some("shared"), payment("2.00"));
    assert_ne!(by_ann.ok(201)["id"], by_bob.await.ok(201)["id"]);
    let id = invoice(w.db(), &bob.org, true).await;
    let home = format!("/api/v1/documents/{id}/payments");
    let bob_home = bob_at_ann.switch(&bob.org).await;
    let by_bob = bob_home.go("POST", &home, Some("shared"), payment("2.00"));
    by_bob.await.ok(201);
    assert_eq!(w.payments().await, 3);
    let tenants = "SELECT count(DISTINCT tenant_id) FROM idempotency_keys WHERE key = 'shared'";
    assert_eq!(w.count(tenants).await, 2);
    let users = "SELECT count(DISTINCT user_id) FROM idempotency_keys WHERE key = 'shared'";
    assert_eq!(w.count(users).await, 2);
    w.drop().await;
}

#[tokio::test]
async fn e2_an_expired_claim_without_effect_is_taken_over() {
    let w = World::new().await;
    let uri = w.payable().await;
    let body = payment("3.00").to_string();
    let print: [u8; 32] = Sha256::digest(format!("POST\n{uri}\n{body}")).into();
    let sql = "INSERT INTO idempotency_keys (tenant_id, user_id, key, fingerprint, status, \
               locked_until) SELECT organization_id, user_id, 'crashed', $1, 'in_progress', \
               now() - interval '1 second' FROM memberships";
    let query = sqlx::query(sql).bind(print.as_slice());
    query.execute(w.db().pool()).await.unwrap();
    let request = w.ann.request("POST", &uri, Some(b"crashed"), &body);
    send(&w.ann.app, request).await.ok(201);
    assert_eq!(w.payments().await, 1);
    w.completed("crashed", "payments.record", 201).await;
    let sql = "SELECT fingerprint FROM idempotency_keys WHERE locked_until > now()";
    let kept: Vec<u8> = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(kept, print);
    w.drop().await;
}

#[tokio::test]
async fn e3_an_expired_claim_with_effect_reports_the_audit_id() {
    let w = World::new().await;
    let uri = w.payable().await;
    w.pay(&uri, Some("lost"), "4.00").await.ok(201);
    let sql = "UPDATE idempotency_keys SET status = 'in_progress', response_status = NULL, \
               response_headers = NULL, response_body = NULL, \
               locked_until = now() - interval '1 second' WHERE key = $1";
    w.system(sql, "lost").await;
    let reply = w.pay(&uri, Some("lost"), "4.00").await;
    reply.fails(409, "idempotency_outcome_unknown");
    let recorded = w.audit_id("payments.record").await;
    assert_eq!(reply.body["error"]["audit_id"], recorded);
    let other = w.pay(&uri, Some("lost"), "5.00").await;
    other.fails(422, "idempotency_key_reused");
    assert_eq!(other.body["error"].get("audit_id"), None);
    let sql = "UPDATE idempotency_keys SET status = 'completed', response_status = 201 \
               WHERE key = $1";
    w.system(sql, "lost").await;
    let reply = w.pay(&uri, Some("lost"), "4.00").await;
    reply.fails(409, "idempotency_replay_unavailable");
    assert_eq!(w.payments().await, 1);
    w.drop().await;
}
