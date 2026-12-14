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

fn reference(step: u64, pointer: &str) -> Value {
    json!({ "$step": step, "$pointer": pointer })
}

fn client_step(name: &str) -> Value {
    json!({ "tool": "clients.create", "input": { "input": { "kind": "company", "name": name } } })
}

fn chain() -> Value {
    let line = json!({
        "description": "Consulting",
        "quantity": "2",
        "unit": "hour",
        "unit_price": "50.00",
        "vat": { "category": "S", "basis_points": 2100 },
    });
    let header = json!({ "client_id": reference(0, "/id") });
    let add = json!({
        "id": reference(1, "/id"),
        "expected_version": reference(1, "/version"),
        "line": line,
    });
    json!({
        "summary": "Draft an invoice for a fictional bakery",
        "steps": [
            client_step("Fictional Bakery BV"),
            { "tool": "documents.create", "input": { "kind": "invoice", "header": header } },
            { "tool": "documents.add_line", "input": add },
        ],
    })
}

fn path(id: &Value, suffix: &str) -> String {
    format!("{PROPOSALS}/{}{suffix}", id.as_str().unwrap())
}

#[tokio::test]
async fn each_route_answers_with_its_success_status() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let (owner, _) = Client::register(&app, "ann@example.test", "Fictional Works").await;
    let created = owner.go("POST", PROPOSALS, chain()).await;
    let created = created.ok(201).clone();
    assert_eq!(created["status"], "pending");
    assert_eq!(created["steps"][1]["effect"], "write");
    assert_eq!(created["steps"][2]["input"]["id"], reference(1, "/id"));
    let id = &created["id"];
    let got = owner.go("GET", &path(id, ""), NO).await;
    assert_eq!(got.ok(200), &created);
    let list = owner
        .go("GET", &format!("{PROPOSALS}?status=pending&limit=5"), NO)
        .await;
    assert_eq!(list.ok(200), &json!({ "proposals": [created] }));
    let none = owner
        .go("GET", &format!("{PROPOSALS}?status=applied"), NO)
        .await;
    assert_eq!(none.ok(200), &json!({ "proposals": [] }));
    let bad = owner
        .go("GET", &format!("{PROPOSALS}?status=open"), NO)
        .await;
    bad.fails(400, "invalid_status");
    let body = json!({ "expected_version": 1, "summary": "Just a client", "steps": [client_step("Fictional Mill")] });
    let updated = owner.go("PUT", &path(id, ""), body).await;
    let updated = updated.ok(200).clone();
    assert_eq!(
        (updated["version"].clone(), updated["summary"].clone()),
        (json!(2), json!("Just a client"))
    );
    let second = owner.go("POST", PROPOSALS, chain()).await.ok(201).clone();
    let rejected = owner
        .go(
            "POST",
            &path(&second["id"], "/reject"),
            json!({ "expected_version": 1 }),
        )
        .await;
    let rejected = rejected.ok(200);
    assert_eq!(rejected["status"], "rejected");
    assert_eq!(rejected["version"], 2);
    let applied = owner
        .go(
            "POST",
            &path(id, "/apply"),
            json!({ "expected_version": 2 }),
        )
        .await;
    let applied = applied.ok(200);
    assert_eq!(applied["status"], "applied");
    assert_eq!(applied["steps"][0]["output"]["name"], "Fictional Mill");
    let bad_id = owner
        .go("GET", &format!("{PROPOSALS}/not-a-uuid"), NO)
        .await;
    bad_id.fails(400, "invalid_id");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e1_applies_a_chained_draft_invoice_end_to_end() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let (owner, registered) = Client::register(&app, "ann@example.test", "Fictional Works").await;
    let member = join_as(db, &app, &registered, "max@example.test", "member").await;
    let created = owner.go("POST", PROPOSALS, chain()).await.ok(201).clone();
    let applied = member
        .go(
            "POST",
            &path(&created["id"], "/apply"),
            json!({ "expected_version": 1 }),
        )
        .await;
    let applied = applied.ok(200).clone();
    assert_eq!(applied["status"], "applied");
    let session = member.go("GET", "/api/v1/auth/session", NO).await;
    let member_id = session.ok(200)["account"]["user"]["id"].clone();
    assert!(member_id.is_string());
    assert_eq!(applied["decided_by"], member_id);
    assert_ne!(applied["created_by"], member_id);
    let documents = owner.go("GET", "/api/v1/documents", NO).await;
    let documents = documents.ok(200)["documents"].as_array().unwrap().clone();
    assert_eq!(documents.len(), 1);
    assert_eq!(documents[0]["id"], applied["steps"][1]["output"]["id"]);
    let document = owner
        .go(
            "GET",
            &format!("/api/v1/documents/{}", documents[0]["id"].as_str().unwrap()),
            NO,
        )
        .await;
    let document = document.ok(200);
    assert_eq!(document["lines"][0]["description"], "Consulting");
    assert_eq!(document["client_id"], applied["steps"][0]["output"]["id"]);
    let audit = owner.go("GET", "/api/v1/audit", NO).await;
    let entries = audit.ok(200)["entries"].as_array().unwrap().clone();
    let kinds: Vec<(&str, &str)> = entries
        .iter()
        .take(4)
        .map(|e| {
            (
                e["command"].as_str().unwrap(),
                e["actor_kind"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        kinds,
        [
            ("ai.apply_proposal", "human"),
            ("documents.add_line", "ai"),
            ("documents.create", "ai"),
            ("clients.create", "ai"),
        ]
    );
    let again = member
        .go(
            "POST",
            &path(&created["id"], "/apply"),
            json!({ "expected_version": 2 }),
        )
        .await;
    again.fails(409, "proposal_not_open");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn signed_out_other_tenant_stale_and_invalid_are_refused() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let (owner, _) = Client::register(&app, "ann@example.test", "Fictional Works").await;
    let (stranger, _) = Client::register(&app, "eve@example.test", "Other Works").await;
    let created = owner.go("POST", PROPOSALS, chain()).await.ok(201).clone();
    let id = &created["id"];
    let anonymous = Client::signed_out(&app);
    anonymous
        .go("GET", PROPOSALS, NO)
        .await
        .fails(401, "unauthorized");
    anonymous
        .go("GET", &path(id, ""), NO)
        .await
        .fails(401, "unauthorized");
    stranger
        .go("GET", &path(id, ""), NO)
        .await
        .fails(404, "not_found");
    let version = json!({ "expected_version": 1 });
    stranger
        .go("POST", &path(id, "/apply"), version.clone())
        .await
        .fails(404, "not_found");
    stranger
        .go("POST", &path(id, "/reject"), version)
        .await
        .fails(404, "not_found");
    let listed = stranger.go("GET", PROPOSALS, NO).await;
    assert_eq!(listed.ok(200), &json!({ "proposals": [] }));
    let stale = json!({ "expected_version": 3 });
    owner
        .go("POST", &path(id, "/apply"), stale.clone())
        .await
        .fails(409, "stale_version");
    owner
        .go("POST", &path(id, "/reject"), stale)
        .await
        .fails(409, "stale_version");
    let body = json!({ "expected_version": 4, "summary": "S", "steps": [client_step("A")] });
    owner
        .go("PUT", &path(id, ""), body)
        .await
        .fails(409, "stale_version");
    let invalid = json!({ "summary": "", "steps": [{ "tool": "clients.get", "input": {} }] });
    let invalid = owner.go("POST", PROPOSALS, invalid).await;
    invalid.fails(422, "validation_failed");
    let fields: Vec<(&str, &str)> = invalid.body["error"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["field"].as_str().unwrap(), f["code"].as_str().unwrap()))
        .collect();
    assert_eq!(
        fields,
        [
            ("summary", "invalid_length"),
            ("steps[0].tool", "write_tool_required")
        ]
    );
    let got = owner.go("GET", &path(id, ""), NO).await;
    assert_eq!(got.ok(200), &created);
    test_db.drop_db().await.unwrap();
}

#[test]
fn proposal_inputs_and_outputs_are_free_form_objects() {
    let schemas = &serde_json::to_value(api::openapi::openapi()).unwrap()["components"]["schemas"];
    assert_eq!(
        schemas["ProposalStepInput"]["properties"]["input"],
        json!({ "type": "object" })
    );
    assert_eq!(
        schemas["ProposalStep"]["properties"]["input"],
        json!({ "type": "object" })
    );
    let output = schemas["ProposalStep"]["properties"]["output"].to_string();
    assert!(output.contains("object"), "{output}");
}

#[tokio::test]
async fn attention_lists_unacknowledged_automatic_work_until_acknowledged() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let (owner, _) = Client::register(&app, "ann@example.test", "Fictional Works").await;
    let (stranger, _) = Client::register(&app, "eve@example.test", "Other Works").await;
    let pending = owner.go("POST", PROPOSALS, chain()).await.ok(201).clone();
    let tools = json!([{ "tool": "clients.create", "level": "notify" }]);
    let policy = json!({ "expected_version": 0, "deadline_days": 2, "tools": tools });
    owner.go("PUT", "/api/v1/ai/autonomy", policy).await.ok(200);
    let body = json!({ "summary": "Add a mill", "steps": [client_step("Fictional Mill")] });
    let notified = owner.go("POST", PROPOSALS, body).await.ok(201).clone();
    assert_eq!(notified["status"], "applied");
    assert_eq!(notified["approval"], "auto_approved");
    assert_eq!(notified["acknowledged_at"], NO);
    assert_eq!(
        (notified["version"].clone(), notified["overdue"].clone()),
        (json!(2), json!(false))
    );
    let ids = |reply: &Reply| -> Vec<Value> {
        let proposals = reply.body["proposals"].as_array().unwrap();
        proposals.iter().map(|p| p["id"].clone()).collect()
    };
    let attention = format!("{PROPOSALS}?attention=true");
    let listed = owner.go("GET", &attention, NO).await;
    assert_eq!(
        ids(&listed),
        [notified["id"].clone(), pending["id"].clone()]
    );
    let all = owner
        .go(
            "GET",
            &format!("{PROPOSALS}?attention=false&status=applied"),
            NO,
        )
        .await;
    assert_eq!(ids(&all), [notified["id"].clone()]);
    let id = &notified["id"];
    let version = |v: i32| json!({ "expected_version": v });
    let anonymous = Client::signed_out(&app);
    let unauthorized = anonymous
        .go("POST", &path(id, "/acknowledge"), version(2))
        .await;
    unauthorized.fails(401, "unauthorized");
    let foreign = stranger
        .go("POST", &path(id, "/acknowledge"), version(2))
        .await;
    foreign.fails(404, "not_found");
    let stale = owner
        .go("POST", &path(id, "/acknowledge"), version(1))
        .await;
    stale.fails(409, "stale_version");
    let open = owner
        .go("POST", &path(&pending["id"], "/acknowledge"), version(1))
        .await;
    open.fails(409, "nothing_to_acknowledge");
    let done = owner
        .go("POST", &path(id, "/acknowledge"), version(2))
        .await;
    let done = done.ok(200);
    assert_eq!(
        (done["version"].clone(), done["approval"].clone()),
        (json!(3), json!("auto_approved"))
    );
    assert!(done["acknowledged_at"].is_string());
    assert_eq!(done["acknowledged_by"], done["created_by"]);
    let again = owner
        .go("POST", &path(id, "/acknowledge"), version(3))
        .await;
    again.fails(409, "nothing_to_acknowledge");
    let listed = owner.go("GET", &attention, NO).await;
    assert_eq!(ids(&listed), [pending["id"].clone()]);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_reader_may_not_change_the_owner_proposal_and_untrusted_is_server_side() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let (owner, registered) = Client::register(&app, "ann@example.test", "Fictional Works").await;
    let reader = join_as(db, &app, &registered, "rob@example.test", "readonly").await;
    let mut body = chain();
    body["untrusted"] = json!(true);
    let created = owner.go("POST", PROPOSALS, body).await.ok(201).clone();
    assert_eq!(created["untrusted"], false);
    let id = &created["id"];
    let version = json!({ "expected_version": 1 });
    let refused = reader.go("POST", &path(id, "/reject"), version).await;
    refused.fails(403, "proposal_not_yours");
    assert_eq!(owner.go("GET", &path(id, ""), NO).await.ok(200), &created);
    test_db.drop_db().await.unwrap();
}
