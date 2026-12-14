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

const PASSWORD: &str = "correct horse battery";
const ORGANIZATION: &str = "/api/v1/organization";
const SESSION: &str = "/api/v1/auth/session";
const NO: Value = Value::Null;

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

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.text);
        assert_eq!(self.body["error"]["code"], code, "{}", self.text);
    }
}

#[derive(Clone)]
struct Client {
    app: Router,
    cookie: String,
    csrf: String,
}

impl Client {
    fn from_reply(app: &Router, reply: &Reply) -> Client {
        assert!(reply.status < 300, "{}", reply.text);
        Client {
            app: app.clone(),
            cookie: format!("session={}", reply.cookie("session")),
            csrf: reply.cookie("csrf"),
        }
    }

    async fn register(app: &Router, email: &str, organization: &str) -> (Client, Value) {
        let body = json!({
            "email": email,
            "password": PASSWORD,
            "display_name": "Ann",
            "organization_name": organization,
        });
        let reply = send(app, "POST", "/api/v1/auth/register", "", "", body).await;
        (Client::from_reply(app, &reply), reply.body)
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        send(&self.app, method, uri, &self.cookie, &self.csrf, body).await
    }

    async fn go_without_csrf(&self, method: &str, uri: &str, body: Value) -> Reply {
        send(&self.app, method, uri, &self.cookie, "", body).await
    }

    async fn rename(&self, name: &str) -> Reply {
        self.go("PATCH", ORGANIZATION, json!({ "name": name }))
            .await
    }

    async fn audit(&self, query: &str) -> Reply {
        self.go("GET", &format!("/api/v1/audit{query}"), NO).await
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

async fn audit_count(db: &Db) -> i64 {
    let query = sqlx::query_scalar("SELECT count(*) FROM audit_log");
    query.fetch_one(db.pool()).await.unwrap()
}

async fn join_as(db: &Db, app: &Router, owner: &Value, email: &str, role: &str) -> Client {
    let (client, account) = Client::register(app, email, &format!("{role} home")).await;
    let org = owner["active_organization_id"]
        .as_str()
        .unwrap()
        .to_string();
    let user = account["account"]["user"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut tx = db.system_tx().await.unwrap();
    let sql = format!(
        "INSERT INTO memberships (organization_id, user_id, role) VALUES ('{org}', '{user}', '{role}')"
    );
    sqlx::query(&sql).execute(tx.conn()).await.unwrap();
    tx.commit().await.unwrap();
    let body = json!({ "organization_id": org });
    let reply = client
        .go("POST", "/api/v1/auth/switch-organization", body)
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text);
    Client::from_reply(app, &reply)
}

#[tokio::test]
async fn e7_owner_renames_with_csrf_and_the_session_shows_it() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let (owner, registered) = Client::register(&app, "ann@example.com", "Acme").await;
    let (_, other) = Client::register(&app, "bob@example.com", "Other Co").await;
    let before = audit_count(db).await;
    owner
        .go_without_csrf("PATCH", ORGANIZATION, json!({ "name": "Nope" }))
        .await
        .fails(403, "csrf_failed");
    assert_eq!(audit_count(db).await, before);
    let reply = owner.rename("  Acme Holding ").await;
    assert_eq!(reply.status, 200, "{}", reply.text);
    let id = registered["active_organization_id"].clone();
    assert_eq!(
        reply.body,
        json!({ "id": id, "name": "Acme Holding", "slug": "acme" })
    );
    assert_eq!(audit_count(db).await, before + 1);
    let session = owner.go("GET", SESSION, NO).await;
    assert_eq!(session.status, 200, "{}", session.text);
    let organization = &session.body["account"]["organizations"][0];
    assert_eq!(organization["name"], "Acme Holding");
    assert_eq!(organization["id"], id);
    let other_id = other["active_organization_id"].clone();
    let sql = "SELECT name FROM organizations WHERE id::text = $1";
    let query = sqlx::query_scalar(sql).bind(other_id.as_str().unwrap());
    let other_name: String = query.fetch_one(db.pool()).await.unwrap();
    assert_eq!(other_name, "Other Co");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e8_readonly_is_denied_and_empty_names_are_invalid() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let (owner, registered) = Client::register(&app, "ann@example.com", "Acme").await;
    let reader = join_as(db, &app, &registered, "rita@example.com", "readonly").await;
    reader
        .rename("Taken Over")
        .await
        .fails(403, "permission_denied");
    let invalid = owner.rename("   ").await;
    invalid.fails(422, "validation_failed");
    assert_eq!(invalid.body["error"]["fields"][0]["field"], "name");
    let session = owner.go("GET", SESSION, NO).await;
    assert_eq!(session.body["account"]["organizations"][0]["name"], "Acme");
    let entries = owner.audit("").await.body["entries"].clone();
    let outcomes: Vec<&Value> = entries
        .as_array()
        .unwrap()
        .iter()
        .map(|e| &e["outcome"])
        .collect();
    assert_eq!(outcomes, [&json!("error"), &json!("denied")]);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e9_owner_lists_audit_newest_first_and_members_are_denied() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let (owner, registered) = Client::register(&app, "ann@example.com", "Acme").await;
    assert_eq!(owner.rename("First").await.status, 200);
    assert_eq!(owner.rename("Second").await.status, 200);
    let reply = owner.audit("").await;
    assert_eq!(reply.status, 200, "{}", reply.text);
    let entries = reply.body["entries"].as_array().unwrap().clone();
    assert_eq!(entries.len(), 2);
    let user = registered["account"]["user"]["id"].clone();
    for (entry, name) in entries.iter().zip(["Second", "First"]) {
        assert_eq!(entry["command"], "org.rename");
        assert_eq!(entry["outcome"], "ok");
        assert_eq!(entry["actor_kind"], "human");
        assert_eq!(entry["actor_user_id"], user);
        assert_eq!(entry["error_code"], NO);
        assert_eq!(entry["input"], json!({ "name": name }));
        assert!(entry["created_at"].as_str().unwrap().ends_with('Z'));
    }
    let one = owner.audit("?limit=1").await;
    assert_eq!(one.body["entries"], json!([entries[0]]));
    let clamped = owner.audit("?limit=1000").await;
    assert_eq!(clamped.status, 200, "{}", clamped.text);
    assert_eq!(clamped.body["entries"], json!(entries));
    let member = join_as(db, &app, &registered, "max@example.com", "member").await;
    member.audit("").await.fails(403, "permission_denied");
    let bookkeeper = join_as(db, &app, &registered, "bo@example.com", "bookkeeper").await;
    let reply = bookkeeper.audit("").await;
    assert_eq!(reply.status, 200, "{}", reply.text);
    assert_eq!(reply.body["entries"], json!(entries));
    test_db.drop_db().await.unwrap();
}
