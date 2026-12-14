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

const METRICS: &str = "/api/v1/ai/metrics";
const PROPOSALS: &str = "/api/v1/ai/proposals";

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
    cookies: Vec<String>,
    body: Value,
    text: String,
}

impl Reply {
    fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let found = self.cookies.iter().find(|c| c.starts_with(&prefix));
        let rest = found.unwrap().get(prefix.len()..).unwrap();
        rest.split(';').next().unwrap().to_string()
    }

    fn ok(&self) -> &Value {
        assert_eq!(self.status, 200, "{}", self.text);
        &self.body
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.text);
        assert_eq!(self.body["error"]["code"], code, "{}", self.text);
    }
}

async fn send(app: &Router, method: &str, uri: &str, session: &Session, body: Value) -> Reply {
    let mut builder = Request::builder().method(method).uri(uri);
    if !session.cookie.is_empty() {
        builder = builder.header(header::COOKIE, &session.cookie);
        builder = builder.header("x-csrf-token", &session.csrf);
    }
    let request = if body.is_null() {
        builder.body(Body::empty()).unwrap()
    } else {
        let builder = builder.header(header::CONTENT_TYPE, "application/json");
        builder.body(Body::from(body.to_string())).unwrap()
    };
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

#[derive(Default)]
struct Session {
    cookie: String,
    csrf: String,
}

impl Session {
    fn from_reply(reply: &Reply) -> Session {
        assert!(reply.status < 300, "{}", reply.text);
        Session {
            cookie: format!("session={}", reply.cookie("session")),
            csrf: reply.cookie("csrf"),
        }
    }
}

async fn register(app: &Router, email: &str) -> (Session, Value) {
    let body = json!({
        "email": email,
        "password": "correct horse battery",
        "display_name": "Ann",
        "organization_name": "Acme",
    });
    let none = Session::default();
    let reply = send(app, "POST", "/api/v1/auth/register", &none, body).await;
    (Session::from_reply(&reply), reply.body)
}

async fn get(app: &Router, uri: &str, session: &Session) -> Reply {
    send(app, "GET", uri, session, Value::Null).await
}

async fn amsterdam_days(db: &Db) -> (String, String) {
    let sql = "SELECT to_char(d - 29, 'YYYY-MM-DD'), to_char(d + 1, 'YYYY-MM-DD') \
               FROM (SELECT (now() AT TIME ZONE 'Europe/Amsterdam')::date AS d) t";
    sqlx::query_as(sql).fetch_one(db.pool()).await.unwrap()
}

async fn insert_proposal(db: &Db, owner: &Value, at: &str) {
    let org = owner["active_organization_id"].as_str().unwrap();
    let user = owner["account"]["user"]["id"].as_str().unwrap();
    let sql = "INSERT INTO ai_proposals (organization_id, created_by, summary, status, due_at, \
               created_at) VALUES ($1::uuid, $2::uuid, 'S', 'pending', now(), $3::timestamptz)";
    let query = sqlx::query(sql).bind(org).bind(user).bind(at);
    query.execute(db.pool()).await.unwrap();
}

#[tokio::test]
async fn r4_the_defaults_are_the_last_thirty_days_in_amsterdam() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let (cookie, owner) = register(&app, "ann@x.test").await;
    let empty = get(&app, METRICS, &cookie).await;
    let (from, to) = amsterdam_days(db).await;
    let body = empty.ok();
    assert_eq!(
        (body["from"].as_str(), body["to"].as_str()),
        (Some(&*from), Some(&*to))
    );
    assert_eq!(body["groups"], json!([]));
    assert_eq!(body["totals"]["created"], 0);
    assert_eq!(body["totals"]["unedited_rate"], Value::Null);
    assert_eq!(body["edits_counted_since"], Value::Null);
    assert_eq!(body["correction_days"], 30);
    let basis = body["corrections_basis"].as_str().unwrap();
    assert!(basis.contains("payments.record reversed by payments.void"));
    insert_proposal(db, &owner, "now").await;
    insert_proposal(db, &owner, "2020-01-01 12:00:00+00").await;
    let reply = get(&app, METRICS, &cookie).await;
    let body = reply.ok();
    assert_eq!(body["totals"]["created"], 1);
    assert_eq!(body["totals"]["pending"], 1);
    let group = json!({ "origin": "api", "tool": "none", "model": "none" });
    let first = &body["groups"][0];
    let keys = json!({ "origin": first["origin"], "tool": first["tool"], "model": first["model"] });
    assert_eq!(keys, group);
    let old = get(
        &app,
        &format!("{METRICS}?from=2020-01-01&to=2020-01-02"),
        &cookie,
    )
    .await;
    let body = old.ok();
    assert_eq!(
        (body["from"].as_str(), body["to"].as_str()),
        (Some("2020-01-01"), Some("2020-01-02"))
    );
    assert_eq!(body["totals"]["created"], 1);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_an_invalid_range_is_refused() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let (cookie, _) = register(&app, "ann@x.test").await;
    let uris = [
        "?from=2026-03-02&to=2026-03-01",
        "?from=2025-03-01&to=2026-03-03",
        "?from=2026-02-30",
        "?to=tomorrow",
    ];
    for query in uris {
        let reply = get(&app, &format!("{METRICS}{query}"), &cookie).await;
        reply.fails(400, "ai_metrics_range_invalid");
    }
    let longest = get(
        &app,
        &format!("{METRICS}?from=2025-03-01&to=2026-03-02"),
        &cookie,
    )
    .await;
    assert_eq!(longest.ok()["to"], "2026-03-02");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_access_follows_the_proposal_read_permission() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let (_, owner) = register(&app, "ann@x.test").await;
    let (reader, account) = register(&app, "rob@x.test").await;
    let org = owner["active_organization_id"].as_str().unwrap();
    let user = account["account"]["user"]["id"].as_str().unwrap();
    let mut tx = db.system_tx().await.unwrap();
    let sql = "INSERT INTO memberships (organization_id, user_id, role) \
               VALUES ($1::uuid, $2::uuid, 'readonly')";
    let query = sqlx::query(sql).bind(org).bind(user);
    query.execute(tx.conn()).await.unwrap();
    tx.commit().await.unwrap();
    insert_proposal(db, &owner, "now").await;
    let body = json!({ "organization_id": org });
    let switch = "/api/v1/auth/switch-organization";
    let reader = Session::from_reply(&send(&app, "POST", switch, &reader, body).await);
    let listed = get(&app, PROPOSALS, &reader).await;
    assert_eq!(listed.ok()["proposals"].as_array().unwrap().len(), 1);
    let metrics = get(&app, METRICS, &reader).await;
    assert_eq!(metrics.ok()["totals"]["created"], 1);
    let outside_proposals = get(&app, PROPOSALS, &Session::default()).await;
    let outside_metrics = get(&app, METRICS, &Session::default()).await;
    assert_eq!(outside_metrics.status, outside_proposals.status);
    assert_eq!(outside_metrics.status, 401);
    assert_eq!(
        outside_metrics.body["error"]["code"],
        outside_proposals.body["error"]["code"]
    );
    test_db.drop_db().await.unwrap();
}
