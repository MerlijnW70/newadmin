#![cfg(test)]

#[path = "../../rompslomp/tests/mock.rs"]
mod mock;

use std::sync::atomic::Ordering;
use std::time::Duration;

use api::openapi::openapi;
use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use config::{AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use mock::{COMPANY, Mock, TOKEN};
use serde_json::{Value, json};
use tower::ServiceExt;

const DRY_RUN: &str = "/api/v1/imports/rompslomp/dry-run";
const COMMIT: &str = "/api/v1/imports/rompslomp";

fn settings(mock: &Mock) -> Settings {
    let base_url = mock.base_url.clone();
    let lookup = move |name: &str| (name == "APP_ROMPSLOMP_BASE_URL").then(|| base_url.clone());
    Settings::from_lookup(&lookup).unwrap()
}

fn app_with(db: &Db, settings: Settings) -> Router {
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    build_router(AppState::new(identity, settings, Some(db.clone())))
}

struct Reply {
    status: u16,
    cookies: Vec<String>,
    body: Value,
    text: String,
}

impl Reply {
    fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let found = self
            .cookies
            .iter()
            .find(|c| c.starts_with(&prefix))
            .unwrap();
        found
            .get(prefix.len()..)
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    }

    fn is(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.text);
        assert!(!self.text.contains(TOKEN), "{}", self.text);
        &self.body
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.is(status)["error"]["code"], code, "{}", self.text);
    }
}

struct User {
    app: Router,
    cookie: String,
    csrf: String,
    org: Value,
}

impl User {
    async fn register(app: &Router, email: &str) -> User {
        let body = json!({ "email": email, "password": "correct horse battery",
                           "display_name": email, "organization_name": email });
        let reply = send(app, "/api/v1/auth/register", "", "", body).await;
        User::from_reply(app, &reply)
    }

    fn from_reply(app: &Router, reply: &Reply) -> User {
        assert!(reply.status < 300, "{}", reply.text);
        User {
            app: app.clone(),
            cookie: format!("session={}", reply.cookie("session")),
            csrf: reply.cookie("csrf"),
            org: reply.body["active_organization_id"].clone(),
        }
    }

    fn on(&self, app: &Router) -> User {
        User {
            app: app.clone(),
            cookie: self.cookie.clone(),
            csrf: self.csrf.clone(),
            org: self.org.clone(),
        }
    }

    async fn post(&self, uri: &str, body: Value) -> Reply {
        send(&self.app, uri, &self.cookie, &self.csrf, body).await
    }

    async fn join(&self, role: &str) -> User {
        let email = format!("{role}@x.test");
        let invited = self
            .post(
                "/api/v1/members/invitations",
                json!({ "email": email, "role": role }),
            )
            .await;
        let token = invited.is(201)["token"].clone();
        let user = User::register(&self.app, &email).await;
        let accepted = user
            .post("/api/v1/invitations/accept", json!({ "token": token }))
            .await;
        accepted.is(200);
        let switch = json!({ "organization_id": self.org });
        let reply = user.post("/api/v1/auth/switch-organization", switch).await;
        User::from_reply(&self.app, &reply)
    }
}

async fn send(app: &Router, uri: &str, cookie: &str, csrf: &str, body: Value) -> Reply {
    let mut builder = Request::builder().method("POST").uri(uri);
    if !cookie.is_empty() {
        builder = builder.header(header::COOKIE, cookie);
    }
    if !csrf.is_empty() {
        builder = builder.header("x-csrf-token", csrf);
    }
    let builder = builder.header(header::CONTENT_TYPE, "application/json");
    let request = builder.body(Body::from(body.to_string())).unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let cookies = response.headers().get_all(header::SET_COOKIE).iter();
    let cookies = cookies.map(|v| v.to_str().unwrap().to_string()).collect();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    Reply {
        status,
        cookies,
        body,
        text,
    }
}

fn request(company_id: &str) -> Value {
    json!({ "token": TOKEN, "company_id": company_id })
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn documents(db: &Db) -> Vec<(String, String, String)> {
    let sql = "SELECT number, kind, status FROM documents ORDER BY number";
    sqlx::query_as(sql).fetch_all(db.pool()).await.unwrap()
}

#[tokio::test]
async fn e6_e7_dry_run_commit_and_rerun_against_the_mock() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let mock = Mock::start().await;
    let app = app_with(db, settings(&mock));
    let owner = User::register(&app, "ann@x.test").await;
    let dry = owner.post(DRY_RUN, request(COMPANY)).await;
    let dry = dry.is(200);
    let adapter = json!({ "contacts": 2, "invoices": 1, "credit_notes": 1, "quotes": 1,
                          "skipped_drafts": 2, "skipped_suppliers": 1 });
    assert_eq!(dry["adapter"], adapter);
    assert_eq!(dry["report"]["source"], "rompslomp");
    assert_eq!(dry["report"]["counts"]["clients"]["create"], 2);
    assert_eq!(dry["report"]["counts"]["documents"]["create"], 3);
    assert_eq!(dry["report"]["errors"], json!([]));
    assert_eq!(count(db, "SELECT count(*) FROM clients").await, 0);
    assert_eq!(count(db, "SELECT count(*) FROM import_runs").await, 0);
    for uri in [DRY_RUN, COMMIT] {
        let bare = send(&app, uri, &owner.cookie, "", request(COMPANY)).await;
        bare.fails(403, "csrf_failed");
    }
    let committed = owner.post(COMMIT, request(COMPANY)).await;
    let committed = committed.is(201);
    assert_eq!(committed["adapter"], adapter);
    assert!(committed["run_id"].is_string());
    assert_eq!(committed["report"]["counts"]["clients"]["create"], 2);
    assert_eq!(committed["report"]["counts"]["documents"]["create"], 3);
    assert_eq!(count(db, "SELECT count(*) FROM clients").await, 2);
    let expected = vec![
        ("2026-0001".into(), "invoice".into(), "imported".into()),
        ("2026-0002".into(), "credit_note".into(), "imported".into()),
        ("2026-O001".into(), "quote".into(), "imported".into()),
    ];
    assert_eq!(documents(db).await, expected);
    let again = owner.post(COMMIT, request(COMPANY)).await;
    let counts = &again.is(201)["report"]["counts"];
    assert_eq!(
        counts["clients"],
        json!({ "create": 0, "link": 0, "already_imported": 2, "error": 0 })
    );
    assert_eq!(counts["documents"]["already_imported"], 3);
    assert_eq!(documents(db).await.len(), 3);
    let audits = "SELECT count(*) FROM audit_log WHERE command = 'imports.commit'";
    assert_eq!(count(db, audits).await, 2);
    let leaks = format!("SELECT count(*) FROM audit_log a WHERE a::text LIKE '%{TOKEN}%'");
    assert_eq!(count(db, &leaks).await, 0);
    let input = "SELECT count(*) FROM audit_log WHERE input->'input' = \
                 '{\"source\": \"rompslomp\", \"clients\": 2, \"documents\": 3}'::jsonb";
    assert_eq!(count(db, input).await, 2);
    assert_eq!(mock.requests_for("quotations").len(), 3);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e5_e7_adapter_errors_ids_and_source_failures() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let mock = Mock::start().await;
    let app = app_with(db, settings(&mock));
    let owner = User::register(&app, "ann@x.test").await;
    for company_id in ["12a", "", "-1", &"1".repeat(21)] {
        let refused = owner.post(DRY_RUN, request(company_id)).await;
        refused.fails(422, "validation_failed");
        let field = json!({ "field": "company_id", "code": "invalid_id",
                            "message": "The company id is a number" });
        assert_eq!(refused.body["error"]["fields"], json!([field]));
        owner
            .post(COMMIT, request(company_id))
            .await
            .fails(422, "validation_failed");
    }
    assert!(mock.requests().is_empty());
    let unknown = owner.post(DRY_RUN, request(&"9".repeat(20))).await;
    unknown.fails(400, "source_not_found");
    mock.state.usd.store(true, Ordering::SeqCst);
    let dry = owner.post(DRY_RUN, request(COMPANY)).await;
    let report = &dry.is(200)["report"];
    let error = json!({ "record_kind": "document", "external_id": "invoice-204",
                        "field": "currency", "code": "unsupported_currency" });
    assert_eq!(report["errors"], json!([error]));
    assert_eq!(report["counts"]["documents"]["error"], 1);
    let plan = json!({ "external_id": "invoice-204", "kind": "invoice", "number": "",
                       "action": "error", "target_id": null });
    assert_eq!(report["documents"][3], plan);
    owner
        .post(COMMIT, request(COMPANY))
        .await
        .fails(409, "import_has_errors");
    assert_eq!(count(db, "SELECT count(*) FROM documents").await, 0);
    assert_eq!(
        count(
            db,
            "SELECT count(*) FROM audit_log WHERE command = 'imports.commit'"
        )
        .await,
        0
    );
    mock.state.usd.store(false, Ordering::SeqCst);
    mock.state.unauthorized.store(true, Ordering::SeqCst);
    for uri in [DRY_RUN, COMMIT] {
        owner
            .post(uri, request(COMPANY))
            .await
            .fails(400, "source_auth_failed");
    }
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn only_managers_reach_the_rompslomp_routes() {
    let test_db = TestDb::create().await.unwrap();
    let mock = Mock::start().await;
    let app = app_with(test_db.db(), settings(&mock));
    let owner = User::register(&app, "ann@x.test").await;
    let bookkeeper = owner.join("bookkeeper").await;
    for uri in [DRY_RUN, COMMIT] {
        let denied = bookkeeper.post(uri, request(COMPANY)).await;
        denied.fails(403, "permission_denied");
        let anonymous = send(&app, uri, "", "", request(COMPANY)).await;
        assert_eq!(anonymous.status, 401, "{}", anonymous.text);
    }
    assert!(mock.requests().is_empty());
    let admin = owner.join("admin").await;
    admin.post(DRY_RUN, request(COMPANY)).await.is(200);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r7_rompslomp_routes_use_the_import_timeout() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let mock = Mock::start().await;
    let owner = User::register(&app_with(db, settings(&mock)), "ann@x.test").await;
    mock.state.delay_ms.store(300, Ordering::SeqCst);
    let mut slow = settings(&mock);
    slow.request_timeout = Duration::from_secs(1);
    let patient = owner.on(&app_with(db, slow.clone()));
    patient.post(DRY_RUN, request(COMPANY)).await.is(200);
    slow.import_timeout = Duration::from_millis(500);
    let hasty = owner.on(&app_with(db, slow));
    hasty
        .post(DRY_RUN, request(COMPANY))
        .await
        .fails(408, "timeout");
    hasty
        .post(COMMIT, request(COMPANY))
        .await
        .fails(408, "timeout");
    let name = json!({ "name": "Renamed Org" });
    let renamed = send(
        &hasty.app,
        "/api/v1/organization",
        &owner.cookie,
        &owner.csrf,
        name,
    )
    .await;
    assert_ne!(renamed.status, 408, "{}", renamed.text);
    test_db.drop_db().await.unwrap();
}

#[test]
fn r7_the_token_is_write_only_in_the_contract() {
    let document = serde_json::to_value(openapi()).unwrap();
    let request = &document["components"]["schemas"]["RompslompImportRequest"];
    let token = json!({ "type": "string", "format": "password", "writeOnly": true });
    assert_eq!(request["properties"]["token"], token);
    assert_eq!(request["required"], json!(["token", "company_id"]));
    let operation = &document["paths"][COMMIT]["post"];
    let body = &operation["requestBody"]["content"]["application/json"]["schema"]["$ref"];
    assert_eq!(body, "#/components/schemas/RompslompImportRequest");
}
