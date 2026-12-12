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

const TOOLS: &str = "/api/v1/ai/tools";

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
}

impl Reply {
    fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let found = self
            .cookies
            .iter()
            .find(|c| c.starts_with(&prefix))
            .unwrap();
        found[prefix.len()..].split(';').next().unwrap().to_string()
    }
}

async fn send(app: &Router, method: &str, uri: &str, auth: &Reply, body: Value) -> Reply {
    let mut builder = Request::builder().method(method).uri(uri);
    if !auth.cookies.is_empty() {
        let cookie = format!("session={}", auth.cookie("session"));
        builder = builder.header(header::COOKIE, cookie);
        builder = builder.header("x-csrf-token", auth.cookie("csrf"));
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
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Reply {
        status,
        cookies,
        body,
    }
}

fn signed_out() -> Reply {
    Reply {
        status: 0,
        cookies: Vec::new(),
        body: Value::Null,
    }
}

async fn register(app: &Router, email: &str, organization: &str) -> Reply {
    let body = json!({
        "email": email,
        "password": "correct horse battery",
        "display_name": "Ann",
        "organization_name": organization,
    });
    let reply = send(app, "POST", "/api/v1/auth/register", &signed_out(), body).await;
    assert_eq!(reply.status, 201, "{}", reply.body);
    reply
}

async fn read_only_member(db: &Db, app: &Router, owner: &Reply) -> Reply {
    let guest = register(app, "rita@example.com", "Rita Home").await;
    let org = owner.body["active_organization_id"].as_str().unwrap();
    let user = guest.body["account"]["user"]["id"].as_str().unwrap();
    let mut tx = db.system_tx().await.unwrap();
    let sql = "INSERT INTO memberships (organization_id, user_id, role) \
               VALUES ($1::uuid, $2::uuid, 'readonly')";
    let query = sqlx::query(sql).bind(org).bind(user);
    query.execute(tx.conn()).await.unwrap();
    tx.commit().await.unwrap();
    let uri = "/api/v1/auth/switch-organization";
    let body = json!({ "organization_id": org });
    let reply = send(app, "POST", uri, &guest, body).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply
}

fn effects(body: &Value) -> Vec<&str> {
    let tools = body["tools"].as_array().unwrap();
    tools
        .iter()
        .map(|t| t["effect"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn owner_sees_all_thirty_one_tools_with_object_schemas() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = register(&app, "ann@example.com", "Fictional Works").await;
    let reply = send(&app, "GET", TOOLS, &owner, Value::Null).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    let tools = reply.body["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 38);
    for tool in tools {
        let keys: Vec<&String> = tool.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["description", "effect", "input_schema", "name"]);
        assert_eq!(tool["input_schema"]["type"], "object", "{}", tool["name"]);
    }
    assert_eq!(tools[0]["name"], "clients.list");
    assert_eq!(tools[2]["name"], "clients.create");
    assert_eq!(tools[2]["effect"], "write");
    let names: Vec<&Value> = tools.iter().map(|t| &t["name"]).collect();
    let expected: Vec<Value> = tools::registry().iter().map(|s| json!(s.name)).collect();
    assert_eq!(names, expected.iter().collect::<Vec<_>>());
    assert_eq!(
        effects(&reply.body)
            .iter()
            .filter(|e| **e == "read")
            .count(),
        13
    );
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn read_only_sees_only_read_tools() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let owner = register(&app, "ann@example.com", "Fictional Works").await;
    let reader = read_only_member(db, &app, &owner).await;
    let reply = send(&app, "GET", TOOLS, &reader, Value::Null).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(effects(&reply.body), ["read"; 12]);
    let names: Vec<&str> = reply.body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "clients.list",
            "clients.get",
            "documents.list",
            "documents.get",
            "payments.list",
            "receivables.list",
            "peppol.transmissions",
            "inbox.list",
            "inbox.get",
            "mail.messages",
            "reminders.list",
            "documents.price_history"
        ]
    );
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn signed_out_is_unauthorized() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let reply = send(&app, "GET", TOOLS, &signed_out(), Value::Null).await;
    assert_eq!(reply.status, 401);
    assert_eq!(reply.body["error"]["code"], "unauthorized");
    test_db.drop_db().await.unwrap();
}

#[test]
fn ai_tools_have_a_free_form_input_schema_and_an_effect() {
    let schemas = &serde_json::to_value(api::openapi::openapi()).unwrap()["components"]["schemas"];
    assert_eq!(
        schemas["AiTool"]["properties"]["input_schema"],
        json!({ "type": "object" })
    );
    assert_eq!(
        schemas["AiTool"]["required"],
        json!(["name", "description", "effect", "input_schema"])
    );
    assert_eq!(
        schemas["Effect"],
        json!({ "type": "string", "enum": ["read", "write"] })
    );
}
