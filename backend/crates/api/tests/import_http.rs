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
const IMPORTS: &str = "/api/v1/imports";
const DRY_RUN: &str = "/api/v1/imports/dry-run";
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

    fn is(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.text);
        &self.body
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.text);
        assert_eq!(self.body["error"]["code"], code, "{}", self.text);
    }
}

struct User {
    app: Router,
    cookie: String,
    csrf: String,
    org: Value,
}

impl User {
    fn from_reply(app: &Router, reply: &Reply) -> User {
        assert!(reply.status < 300, "{}", reply.text);
        User {
            app: app.clone(),
            cookie: format!("session={}", reply.cookie("session")),
            csrf: reply.cookie("csrf"),
            org: reply.body["active_organization_id"].clone(),
        }
    }

    async fn register(app: &Router, email: &str) -> User {
        let body = json!({
            "email": email,
            "password": PASSWORD,
            "display_name": email,
            "organization_name": email,
        });
        let reply = send(app, "POST", "/api/v1/auth/register", "", "", body).await;
        User::from_reply(app, &reply)
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        send(&self.app, method, uri, &self.cookie, &self.csrf, body).await
    }

    async fn join(&self, role: &str) -> User {
        let email = format!("{role}@x.test");
        let invite = json!({ "email": email, "role": role });
        let invited = self.go("POST", "/api/v1/members/invitations", invite).await;
        let token = invited.is(201)["token"].clone();
        let user = User::register(&self.app, &email).await;
        let accept = json!({ "token": token });
        let accepted = user.go("POST", "/api/v1/invitations/accept", accept).await;
        accepted.is(200);
        let switch = json!({ "organization_id": self.org });
        let reply = user
            .go("POST", "/api/v1/auth/switch-organization", switch)
            .await;
        User::from_reply(&self.app, &reply)
    }
}

fn text_of(body: &Value) -> String {
    match body {
        Value::String(raw) => raw.clone(),
        other => other.to_string(),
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
        builder.body(Body::from(text_of(&body))).unwrap()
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

fn batch(clients: usize, name: &str) -> Value {
    let clients: Vec<Value> = (0..clients)
        .map(|n| json!({ "external_id": format!("c{n}"), "kind": "person", "name": name }))
        .collect();
    let documents = json!([{
        "external_id": "d1", "kind": "invoice", "number": "F-2026-0042",
        "client_external_id": "c0", "issue_date": "2026-11-02",
        "lines": [{ "description": "Work", "quantity": "1", "unit_price": "100.00",
                    "vat": { "category": "S", "basis_points": 2100 } }],
    }]);
    json!({ "source": "manual", "batch": { "clients": clients, "documents": documents } })
}

#[tokio::test]
async fn e9_dry_run_commit_and_list_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let body = batch(2, "Test Person");
    let report = owner.go("POST", DRY_RUN, body.clone()).await;
    let report = report.is(200);
    assert_eq!(report["clients"][1]["action"], "create");
    assert_eq!(report["documents"][0]["action"], "create");
    assert_eq!(report["counters"][0]["next"], 43);
    let empty = owner.go("GET", IMPORTS, NO).await;
    assert_eq!(empty.is(200), &json!({ "runs": [] }));
    let bare = send(&app, "POST", IMPORTS, &owner.cookie, "", body.clone()).await;
    bare.fails(403, "csrf_failed");
    let bare = send(&app, "POST", DRY_RUN, &owner.cookie, "", body.clone()).await;
    bare.fails(403, "csrf_failed");
    let committed = owner.go("POST", IMPORTS, body.clone()).await;
    let committed = committed.is(201);
    assert_eq!(committed["report"]["counts"]["clients"]["create"], 2);
    let run_id = committed["run_id"].clone();
    let listed = owner.go("GET", IMPORTS, NO).await;
    let runs = &listed.is(200)["runs"];
    assert_eq!(runs.as_array().unwrap().len(), 1);
    assert_eq!(runs[0]["id"], run_id);
    assert_eq!(runs[0]["source"], "manual");
    assert_eq!(runs[0]["summary"]["documents"]["create"], 1);
    assert!(runs[0]["created_at"].as_str().unwrap().ends_with('Z'));
    let again = owner.go("POST", DRY_RUN, body).await;
    assert_eq!(again.is(200)["documents"][0]["action"], "already_imported");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e8_only_managers_reach_the_import_routes() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let body = batch(1, "Test Person");
    for role in ["bookkeeper", "member"] {
        let user = owner.join(role).await;
        for (method, uri, body) in [
            ("POST", DRY_RUN, &body),
            ("POST", IMPORTS, &body),
            ("GET", IMPORTS, &NO),
        ] {
            let denied = user.go(method, uri, body.clone()).await;
            denied.fails(403, "permission_denied");
        }
    }
    let admin = owner.join("admin").await;
    admin.go("POST", DRY_RUN, body).await.is(200);
    admin.go("GET", IMPORTS, NO).await.is(200);
    let anonymous = send(&app, "GET", IMPORTS, "", "", NO).await;
    assert_eq!(anonymous.status, 401, "{}", anonymous.text);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e9_imports_take_up_to_twenty_five_megabytes_and_five_thousand_clients() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let name = "N".repeat(200);
    let large = batch(5001, &name);
    assert!(large.to_string().len() > 1_048_576);
    for uri in [DRY_RUN, IMPORTS] {
        let refused = owner.go("POST", uri, large.clone()).await;
        refused.fails(409, "batch_too_large");
    }
    let limit = 25 * 1024 * 1024;
    let padded = |size: usize| {
        let text = batch(1, "Test Person").to_string();
        Value::String(format!("{text}{}", " ".repeat(size - text.len())))
    };
    let fits = owner.go("POST", DRY_RUN, padded(limit)).await;
    fits.is(200);
    let over = owner.go("POST", DRY_RUN, padded(limit + 1)).await;
    over.fails(413, "payload_too_large");
    let clients = "/api/v1/clients";
    let client = json!({ "kind": "person", "name": name });
    let text = client.to_string();
    let general = Value::String(format!("{text}{}", " ".repeat(1_048_577 - text.len())));
    owner
        .go("POST", clients, general)
        .await
        .fails(413, "payload_too_large");
    test_db.drop_db().await.unwrap();
}
