use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderValue, Request, header};
use config::{AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

pub const NO: Value = Value::Null;

pub struct Reply {
    pub status: u16,
    pub replayed: Option<String>,
    pub content_type: Option<String>,
    pub cookies: Vec<String>,
    pub body: Value,
    pub text: String,
}

impl Reply {
    pub fn ok(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.text);
        assert_eq!(self.replayed, None);
        &self.body
    }

    pub fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.text);
        assert_eq!(self.body["error"]["code"], code, "{}", self.text);
        assert_eq!(self.replayed, None);
    }

    pub fn replays(&self, first: &Reply) {
        assert_eq!(self.replayed.as_deref(), Some("true"));
        assert_eq!(
            (self.status, &self.content_type, &self.text),
            (first.status, &first.content_type, &first.text)
        );
    }

    pub fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let found = self.cookies.iter().find(|c| c.starts_with(&prefix));
        let rest = found.unwrap().get(prefix.len()..).unwrap();
        rest.split(';').next().unwrap().to_string()
    }
}

pub async fn send(app: &Router, request: Request<Body>) -> Reply {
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
pub struct User {
    pub app: Router,
    pub cookie: String,
    pub csrf: String,
    pub org: String,
}

impl User {
    pub async fn register(app: &Router, email: &str, organization: &str) -> User {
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

    pub fn signed_in_as(app: &Router) -> User {
        User {
            app: app.clone(),
            cookie: String::new(),
            csrf: String::new(),
            org: String::new(),
        }
    }

    pub fn signed_in(app: &Router, reply: &Reply) -> User {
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

    pub async fn switch(&self, org: &str) -> User {
        let body = json!({ "organization_id": org });
        let reply = self
            .go("POST", "/api/v1/auth/switch-organization", None, body)
            .await;
        User::signed_in(&self.app, &reply)
    }

    pub fn request(
        &self,
        method: &str,
        uri: &str,
        key: Option<&[u8]>,
        body: &str,
    ) -> Request<Body> {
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

    pub async fn go(&self, method: &str, uri: &str, key: Option<&str>, body: Value) -> Reply {
        let request = self.request(method, uri, key.map(str::as_bytes), &body.to_string());
        send(&self.app, request).await
    }
}

pub async fn invoice(db: &Db, org: &str, issued: bool) -> String {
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
    let mut conn = db.pool().acquire().await.unwrap();
    let uuid = sqlx::types::Uuid::parse_str(&id).unwrap();
    let frozen = documents::freeze(&mut conn, uuid).await.unwrap();
    let sql = "UPDATE documents SET status = 'issued', number = 'F-2026-0001', \
               issue_date = DATE '2026-01-05', seller = '{}'::jsonb, buyer = '{}'::jsonb, \
               frozen_totals = $3 WHERE id = $1::uuid AND $2";
    let query = sqlx::query(sql).bind(&id).bind(issued).bind(frozen);
    query.execute(&mut *conn).await.unwrap();
    id
}

pub fn payment(amount: &str) -> Value {
    json!({ "amount": amount, "paid_on": "2026-01-10", "method": "bank_transfer" })
}

pub struct World {
    pub test_db: TestDb,
    pub ann: User,
}

impl World {
    pub async fn new() -> World {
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

    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub async fn payable(&self) -> String {
        let id = invoice(self.db(), &self.ann.org, true).await;
        format!("/api/v1/documents/{id}/payments")
    }

    pub async fn pay(&self, uri: &str, key: Option<&str>, amount: &str) -> Reply {
        self.ann.go("POST", uri, key, payment(amount)).await
    }

    pub async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    pub async fn payments(&self) -> i64 {
        self.count("SELECT count(*) FROM payments").await
    }

    pub async fn keys(&self) -> i64 {
        self.count("SELECT count(*) FROM idempotency_keys").await
    }

    pub async fn audit_id(&self, command: &str) -> i64 {
        let sql = "SELECT max(id) FROM audit_log WHERE command = $1 AND outcome = 'ok'";
        let query = sqlx::query_scalar(sql).bind(command);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    pub async fn system(&self, sql: &str, key: &str) {
        let query = sqlx::query(sql).bind(key);
        query.execute(self.db().pool()).await.unwrap();
    }

    pub async fn completed(&self, key: &str, command: &str, status: i32) {
        let sql = "SELECT status, effect_committed_at IS NOT NULL, audit_id, response_status \
                   FROM idempotency_keys WHERE key = $1";
        let query = sqlx::query_as(sql).bind(key);
        let row: (String, bool, Option<i64>, Option<i32>) =
            query.fetch_one(self.db().pool()).await.unwrap();
        let audit_id = Some(self.audit_id(command).await);
        assert_eq!(row, ("completed".to_string(), true, audit_id, Some(status)));
    }

    pub async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}
