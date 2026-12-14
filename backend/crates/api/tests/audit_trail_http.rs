#![cfg(test)]

use api::openapi::openapi;
use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use commands::{Command, SubjectType, execute, subject_trail};
use config::{AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use kernel::{Actor, ActorKind, MembershipRole as R, TenantId, UserId};
use proposals::{
    AcknowledgeProposal, CreateProposal, Proposal, ProposalStepInput, RejectProposal,
    ToolAutonomyInput, UpdateAutonomy, UpdateProposal, settle,
};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

const NO: Value = Value::Null;
const EXPORT: &str = "/api/v1/audit/export";

fn app(db: &Db) -> Router {
    let settings = Settings::from_lookup(&|_| None).unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    build_router(AppState::new(identity, settings, Some(db.clone())))
}

fn subject(kind: &str, id: &str) -> String {
    format!("/api/v1/audit/subjects/{kind}/{id}")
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

struct World {
    test_db: TestDb,
    app: Router,
    owner: Client,
    member: Client,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let app = app(test_db.db());
        let (owner, registered) =
            Client::register(&app, "ann@example.test", "Fictional Works").await;
        let member = join_as(
            test_db.db(),
            &app,
            &registered,
            "max@example.test",
            "member",
        )
        .await;
        World {
            test_db,
            app,
            owner,
            member,
        }
    }

    async fn client(&self) -> Value {
        let body = json!({ "kind": "company", "name": "Fictional Bakery BV" });
        let reply = self.owner.go("POST", "/api/v1/clients", body).await;
        reply.ok(201).clone()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

#[tokio::test]
async fn r7_the_subject_trail_route() {
    let w = World::new().await;
    let created = w.client().await;
    let id = created["id"].as_str().unwrap();
    let reply = w.owner.go("GET", &subject("client", id), NO).await;
    let entries = reply.ok(200)["entries"].as_array().unwrap().clone();
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry["command"], "clients.create");
    assert_eq!(entry["actor_kind"], "human");
    assert_eq!(entry["subject_type"], "client");
    assert_eq!(entry["subject_id"], created["id"]);
    assert_eq!((&entry["proposal_id"], &entry["ai_model"]), (&NO, &NO));
    assert_eq!(entry["input"]["output"], created);
    let other = w.owner.go("GET", &subject("document", id), NO).await;
    assert_eq!(other.ok(200)["entries"], json!([]));
    let unknown = w.owner.go("GET", &subject("invoice", id), NO).await;
    unknown.fails(400, "invalid_subject_type");
    let bad_id = w.owner.go("GET", &subject("client", "nope"), NO).await;
    bad_id.fails(400, "invalid_id");
    let denied = w.member.go("GET", &subject("client", id), NO).await;
    denied.fails(403, "permission_denied");
    let anonymous = Client::signed_out(&w.app);
    let reply = anonymous.go("GET", &subject("client", id), NO).await;
    reply.fails(401, "unauthorized");
    w.drop().await;
}

#[tokio::test]
async fn r7_the_export_route_pages_by_id() {
    let w = World::new().await;
    for _ in 0..3 {
        w.client().await;
    }
    let all = w.owner.go("GET", EXPORT, NO).await.ok(200).clone();
    let entries = all["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(all["next_after_id"], NO);
    let ids: Vec<i64> = entries.iter().map(|e| e["id"].as_i64().unwrap()).collect();
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(entries.iter().all(|e| e["subject_type"] == "client"));
    let first = w.owner.go("GET", &format!("{EXPORT}?limit=2"), NO).await;
    let first = first.ok(200).clone();
    assert_eq!(first["next_after_id"], ids[1]);
    let uri = format!("{EXPORT}?limit=2&after_id={}", ids[1]);
    let rest = w.owner.go("GET", &uri, NO).await.ok(200).clone();
    assert_eq!(rest["entries"][0]["id"], ids[2]);
    assert_eq!(rest["next_after_id"], NO);
    let bad = w.owner.go("GET", &format!("{EXPORT}?limit=many"), NO).await;
    assert_eq!(bad.status, 400, "{}", bad.text);
    w.member
        .go("GET", EXPORT, NO)
        .await
        .fails(403, "permission_denied");
    let anonymous = Client::signed_out(&w.app);
    anonymous
        .go("GET", EXPORT, NO)
        .await
        .fails(401, "unauthorized");
    w.drop().await;
}

#[tokio::test]
async fn r5_http_proposals_are_api_and_ignore_provenance_in_the_body() {
    let w = World::new().await;
    let body = json!({
        "summary": "Add a bakery",
        "steps": [{ "tool": "clients.create",
                    "input": { "input": { "kind": "company", "name": "Fictional Bakery BV" } } }],
        "rationale": "  Asked by the bookkeeper  ",
        "origin": "mcp",
        "model": "smuggled-model",
        "usage_id": "00000000-0000-0000-0000-000000000001",
    });
    let reply = w.owner.go("POST", "/api/v1/ai/proposals", body).await;
    let proposal = reply.ok(201).clone();
    assert_eq!(proposal["origin"], "api");
    assert_eq!(proposal["model"], NO);
    assert_eq!(proposal["usage_id"], NO);
    assert_eq!(proposal["rationale"], "Asked by the bookkeeper");
    let id = proposal["id"].as_str().unwrap();
    let trail = w.owner.go("GET", &subject("proposal", id), NO).await;
    let entries = trail.ok(200)["entries"].clone();
    assert_eq!(entries[0]["command"], "ai.create_proposal");
    assert_eq!(entries[0]["input"]["output"]["origin"], "api");
    let steps = proposal["steps"].as_array().unwrap().iter();
    let steps: Vec<Value> = steps
        .map(|s| json!({ "tool": s["tool"], "input": s["input"] }))
        .collect();
    let long = json!({ "summary": "Add", "steps": steps, "rationale": "r".repeat(4001) });
    let reply = w.owner.go("POST", "/api/v1/ai/proposals", long).await;
    reply.fails(422, "validation_failed");
    let fields = &reply.body["error"]["fields"];
    assert_eq!(fields[0]["field"], "rationale", "{}", reply.text);
    assert_eq!(fields[0]["code"], "invalid_length", "{}", reply.text);
    w.drop().await;
}

fn properties(document: &Value, schema: &str) -> Vec<String> {
    let found = &document["components"]["schemas"][schema];
    let mut objects = vec![found.clone()];
    objects.extend(found["allOf"].as_array().cloned().unwrap_or_default());
    let mut names: Vec<String> = objects
        .iter()
        .filter_map(|o| o["properties"].as_object())
        .flat_map(|p| p.keys().cloned())
        .collect();
    names.sort();
    names
}

#[test]
fn r7_the_contract_names_every_new_field() {
    let document = serde_json::to_value(openapi()).unwrap();
    let trail = properties(&document, "TrailEntry");
    for field in ["ai_model", "proposal_id", "subject_id", "subject_type"] {
        assert!(trail.contains(&field.to_string()), "{field}");
    }
    let all_of = &document["components"]["schemas"]["TrailEntry"]["allOf"][0]["$ref"];
    assert_eq!(all_of, "#/components/schemas/AuditEntry");
    assert_eq!(
        properties(&document, "TrailPage"),
        ["entries", "next_after_id"]
    );
    assert_eq!(properties(&document, "TrailBody"), ["entries"]);
    let proposal = properties(&document, "Proposal");
    for field in ["model", "origin", "rationale", "usage_id"] {
        assert!(proposal.contains(&field.to_string()), "{field}");
    }
    let body = properties(&document, "ProposalCreateBody");
    assert_eq!(body, ["rationale", "steps", "summary"]);
    let subject = &document["components"]["schemas"]["SubjectType"]["enum"];
    assert_eq!(
        *subject,
        json!([
            "client",
            "document",
            "payment",
            "proposal",
            "bank_statement",
            "bank_transaction"
        ])
    );
    for path in [
        "/api/v1/audit/subjects/{subject_type}/{id}",
        "/api/v1/audit/export",
    ] {
        let operation = &document["paths"][path]["get"];
        assert_eq!(operation["tags"], json!(["audit"]), "{path}");
        assert!(operation["responses"]["200"].is_object(), "{path}");
    }
    let request = &document["paths"]["/api/v1/ai/proposals"]["post"]["requestBody"];
    let schema = &request["content"]["application/json"]["schema"]["$ref"];
    assert_eq!(schema, "#/components/schemas/ProposalCreateBody");
}

struct Direct {
    test_db: TestDb,
    actor: Actor,
    org: TenantId,
}

impl Direct {
    async fn new() -> Direct {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Alpha', 'alpha') RETURNING id";
        let org = TenantId::from_uuid(sqlx::query_scalar(sql).fetch_one(pool).await.unwrap());
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@x.test', 'U') RETURNING id";
        let user = UserId::from_uuid(sqlx::query_scalar(sql).fetch_one(pool).await.unwrap());
        let actor = Actor {
            user_id: user,
            kind: ActorKind::Human,
        };
        Direct {
            test_db,
            actor,
            org,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn run<C: Command>(&self, cmd: C) -> C::Output {
        execute(self.db(), self.actor, self.org, R::Owner, cmd)
            .await
            .unwrap()
    }

    async fn trail(&self, subject: SubjectType, id: &Value) -> Vec<(String, Value)> {
        let id: Uuid = serde_json::from_value(id.clone()).unwrap();
        let rows = subject_trail(self.db(), self.org, subject, id)
            .await
            .unwrap();
        let rows = rows.into_iter();
        rows.map(|r| (r.entry.command, r.entry.input["output"].clone()))
            .collect()
    }
}

fn row(command: &str, output: &Value) -> (String, Value) {
    (command.to_string(), output.clone())
}

#[tokio::test]
async fn r3_proposal_commands_record_the_proposal_and_full_output() {
    let w = Direct::new().await;
    let steps = vec![ProposalStepInput {
        tool: "clients.create".into(),
        input: json!({ "input": { "kind": "company", "name": "Fictional Bakery BV" } }),
    }];
    let create = || CreateProposal {
        summary: "Add a bakery".into(),
        steps: steps.clone(),
        ..CreateProposal::default()
    };
    let proposal = w.run(create()).await;
    let update = UpdateProposal {
        id: proposal.id,
        expected_version: proposal.version,
        summary: "Add the bakery".into(),
        steps: steps.clone(),
    };
    let updated = w.run(update).await;
    let rejected = w
        .run(RejectProposal {
            id: updated.id,
            expected_version: updated.version,
        })
        .await;
    let value = |p: &Proposal| serde_json::to_value(p).unwrap();
    let expected = [
        row("ai.create_proposal", &value(&proposal)),
        row("ai.update_proposal", &value(&updated)),
        row("ai.reject_proposal", &value(&rejected)),
    ];
    assert_eq!(
        w.trail(SubjectType::Proposal, &json!(proposal.id)).await,
        expected
    );
    let tools = vec![ToolAutonomyInput {
        tool: "clients.create".into(),
        level: "notify".into(),
        max_amount: None,
        max_amount_per_day: None,
    }];
    w.run(UpdateAutonomy {
        expected_version: 0,
        deadline_days: 3,
        tools,
    })
    .await;
    let created = w.run(create()).await;
    let user = w.actor.user_id;
    let settled = settle(w.db(), user, w.org, R::Owner, created.id)
        .await
        .unwrap();
    let acknowledged = w
        .run(AcknowledgeProposal {
            id: settled.id,
            expected_version: settled.version,
        })
        .await;
    let expected = [
        row("ai.create_proposal", &value(&created)),
        row("ai.acknowledge_proposal", &value(&acknowledged)),
    ];
    assert_eq!(
        w.trail(SubjectType::Proposal, &json!(created.id)).await,
        expected
    );
    w.test_db.drop_db().await.unwrap();
}
