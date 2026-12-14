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

const AUTONOMY: &str = "/api/v1/ai/autonomy";
const PROPOSALS: &str = "/api/v1/ai/proposals";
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

    fn ok(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.text);
        &self.body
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

    fn signed_out(app: &Router) -> Client {
        Client {
            app: app.clone(),
            cookie: String::new(),
            csrf: String::new(),
        }
    }

    async fn register(app: &Router, email: &str, organization: &str) -> (Client, Value) {
        let body = json!({
            "email": email,
            "password": "correct horse battery",
            "display_name": "Ann",
            "organization_name": organization,
        });
        let reply = send(app, "POST", "/api/v1/auth/register", "", "", body).await;
        (Client::from_reply(app, &reply), reply.body)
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

async fn join_as(db: &Db, app: &Router, owner: &Value, email: &str, role: &str) -> Client {
    let (client, account) = Client::register(app, email, &format!("{role} home")).await;
    let org = owner["active_organization_id"].as_str().unwrap();
    let user = account["account"]["user"]["id"].as_str().unwrap();
    let mut tx = db.system_tx().await.unwrap();
    let sql = "INSERT INTO memberships (organization_id, user_id, role) \
               VALUES ($1::uuid, $2::uuid, $3)";
    let query = sqlx::query(sql).bind(org).bind(user).bind(role);
    query.execute(tx.conn()).await.unwrap();
    tx.commit().await.unwrap();
    let body = json!({ "organization_id": org });
    let reply = client
        .go("POST", "/api/v1/auth/switch-organization", body)
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text);
    Client::from_reply(app, &reply)
}

fn fields(reply: &Reply) -> Vec<(String, String)> {
    let fields = reply.body["error"]["fields"].as_array().unwrap();
    fields
        .iter()
        .map(|f| {
            (
                f["field"].as_str().unwrap().into(),
                f["code"].as_str().unwrap().into(),
            )
        })
        .collect()
}

fn policy(version: i32, days: i32, tools: Value) -> Value {
    json!({ "expected_version": version, "deadline_days": days, "tools": tools })
}

fn client_step() -> Value {
    json!({ "tool": "clients.create", "input": { "input": { "kind": "company", "name": "Fictional Mill BV" } } })
}

#[tokio::test]
async fn autonomy_routes_answer_200_401_403_409_and_422() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let (owner, registered) = Client::register(&app, "ann@example.test", "Fictional Works").await;
    let member = join_as(db, &app, &registered, "max@example.test", "member").await;
    let anonymous = Client::signed_out(&app);
    anonymous
        .go("GET", AUTONOMY, NO)
        .await
        .fails(401, "unauthorized");
    let body = policy(0, 3, json!([]));
    anonymous
        .go("PUT", AUTONOMY, body.clone())
        .await
        .fails(401, "unauthorized");
    let initial = owner.go("GET", AUTONOMY, NO).await.ok(200).clone();
    assert_eq!(
        (initial["version"].clone(), initial["deadline_days"].clone()),
        (json!(0), json!(3))
    );
    let tools = initial["tools"].as_array().unwrap();
    let writes: Vec<&str> = tools::registry()
        .iter()
        .filter(|spec| spec.effect == tools::Effect::Write)
        .map(|spec| spec.name)
        .collect();
    let listed: Vec<&str> = tools.iter().map(|t| t["tool"].as_str().unwrap()).collect();
    assert_eq!(listed, writes);
    let create = json!({ "tool": "clients.create", "level": "propose", "max_amount": null, "max_amount_per_day": null, "auto_allowed": true });
    let found = tools.iter().find(|t| t["tool"] == "clients.create");
    assert_eq!(found, Some(&create));
    let issue = tools
        .iter()
        .find(|t| t["tool"] == "documents.issue")
        .unwrap();
    assert_eq!(issue["auto_allowed"], false);
    assert_eq!(member.go("GET", AUTONOMY, NO).await.ok(200), &initial);
    member
        .go("PUT", AUTONOMY, body)
        .await
        .fails(403, "permission_denied");
    let tools = json!([
        { "tool": "clients.create", "level": "notify" },
        { "tool": "payments.record", "level": "autonomous", "max_amount": "500", "max_amount_per_day": "1000" },
    ]);
    let updated = owner
        .go("PUT", AUTONOMY, policy(0, 4, tools))
        .await
        .ok(200)
        .clone();
    assert_eq!(
        (updated["version"].clone(), updated["deadline_days"].clone()),
        (json!(1), json!(4))
    );
    assert_eq!(updated["tools"][0]["level"], "notify");
    let record = json!({ "tool": "payments.record", "level": "autonomous", "max_amount": "500.00", "max_amount_per_day": "1000.00", "auto_allowed": true });
    assert_eq!(
        updated["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["tool"] == "payments.record"),
        Some(&record)
    );
    assert_eq!(member.go("GET", AUTONOMY, NO).await.ok(200), &updated);
    let stale = owner.go("PUT", AUTONOMY, policy(0, 4, json!([]))).await;
    stale.fails(409, "stale_version");
    let invalid = json!([{ "tool": "clients.list", "level": "notify", "max_amount": "-1", "max_amount_per_day": "0" }]);
    let invalid = owner.go("PUT", AUTONOMY, policy(1, 0, invalid)).await;
    invalid.fails(422, "validation_failed");
    let expected = [
        ("deadline_days", "invalid_range"),
        ("tools[0].tool", "write_tool_required"),
        ("tools[0].max_amount", "invalid_amount"),
        ("tools[0].max_amount_per_day", "invalid_amount"),
    ]
    .map(|(f, c)| (f.to_string(), c.to_string()));
    assert_eq!(fields(&invalid), expected);
    assert_eq!(owner.go("GET", AUTONOMY, NO).await.ok(200), &updated);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_issuing_is_never_automatic() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let (owner, _) = Client::register(&app, "ann@example.test", "Fictional Works").await;
    let issue = json!([{ "tool": "documents.issue", "level": "autonomous" }]);
    let refused = owner.go("PUT", AUTONOMY, policy(0, 3, issue)).await;
    refused.fails(422, "validation_failed");
    let expected = [(
        "tools[0].level".to_string(),
        "approval_required".to_string(),
    )];
    assert_eq!(fields(&refused), expected);
    let tools = json!([
        { "tool": "clients.create", "level": "autonomous" },
        { "tool": "documents.issue", "level": "propose" },
    ]);
    owner.go("PUT", AUTONOMY, policy(0, 3, tools)).await.ok(200);
    let issue = json!({ "tool": "documents.issue", "input": { "id": "67e55044-10b1-426f-9247-bb680e5fe0c8", "expected_version": 1 } });
    let body = json!({ "summary": "Add and issue", "steps": [client_step(), issue] });
    let held = owner.go("POST", PROPOSALS, body).await.ok(201).clone();
    assert_eq!(
        (held["status"].clone(), held["approval"].clone()),
        (json!("pending"), json!("pending_review"))
    );
    assert_eq!(
        (held["version"].clone(), held["decided_at"].clone()),
        (json!(1), Value::Null)
    );
    let body = json!({ "summary": "Add a mill", "steps": [client_step()] });
    let applied = owner.go("POST", PROPOSALS, body).await.ok(201).clone();
    assert_eq!(
        (applied["status"].clone(), applied["approval"].clone()),
        (json!("applied"), json!("auto_approved"))
    );
    assert_eq!(
        (
            applied["policy_version"].clone(),
            applied["decided_by"].clone()
        ),
        (json!(1), Value::Null)
    );
    assert!(applied["acknowledged_at"].is_string());
    let clients = owner.go("GET", "/api/v1/clients", NO).await;
    assert_eq!(clients.ok(200)["clients"][0]["name"], "Fictional Mill BV");
    test_db.drop_db().await.unwrap();
}
