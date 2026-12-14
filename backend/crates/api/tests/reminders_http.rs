#![cfg(test)]

use std::sync::Arc;
use std::time::Duration;

use agents::CreateGrant;
use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, header};
use commands::execute;
use config::{AppIdentity, OutboxSettings, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use kernel::{Actor, ActorKind, MembershipRole, TenantId, UserId};
use mail::MailSender;
use mail_transport::MemoryMailer;
use outbox::Registry;
use reminders::prepare_due;
use serde_json::{Value, json};
use sqlx::types::Uuid;
use tokio::time::timeout;
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
const NO: Value = Value::Null;
const WAIT: Duration = Duration::from_secs(30);
const POLICY: &str = "/api/v1/reminders/policy";
const LIST: &str = "/api/v1/reminders";

struct Reply {
    status: u16,
    headers: HeaderMap,
    body: Value,
    text: String,
}

impl Reply {
    fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let cookies = self.headers.get_all(header::SET_COOKIE).iter();
        let mut values = cookies.map(|value| value.to_str().unwrap());
        let found = values.find(|cookie| cookie.starts_with(&prefix)).unwrap();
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
        &self.body
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.text);
        assert_eq!(self.body["error"]["code"], code, "{}", self.text);
    }
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Value,
) -> Reply {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = if body.is_null() {
        builder.body(Body::empty()).unwrap()
    } else {
        let builder = builder.header(header::CONTENT_TYPE, "application/json");
        builder.body(Body::from(body.to_string())).unwrap()
    };
    let response = timeout(WAIT, app.clone().oneshot(request))
        .await
        .unwrap()
        .unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    Reply {
        status,
        headers,
        body,
        text,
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
        let reply = send(app, "POST", "/api/v1/auth/register", &[], body).await;
        User::from_reply(app, &reply)
    }

    async fn with(&self, method: &str, uri: &str, extra: &[(&str, &str)], body: Value) -> Reply {
        let mut headers = vec![
            ("cookie", self.cookie.as_str()),
            ("x-csrf-token", self.csrf.as_str()),
        ];
        headers.extend_from_slice(extra);
        send(&self.app, method, uri, &headers, body).await
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        self.with(method, uri, &[], body).await
    }

    async fn join(&self, role: &str) -> User {
        let email = format!("{role}@example.com");
        let invite = json!({ "email": email, "role": role });
        let invited = self.go("POST", "/api/v1/members/invitations", invite).await;
        let token = invited.is(201)["token"].clone();
        let user = User::register(&self.app, &email).await;
        let accepted = user.go(
            "POST",
            "/api/v1/invitations/accept",
            json!({ "token": token }),
        );
        accepted.await.is(200);
        let switch = json!({ "organization_id": self.org });
        let reply = user
            .go("POST", "/api/v1/auth/switch-organization", switch)
            .await;
        User::from_reply(&self.app, &reply)
    }

    fn tenant(&self) -> TenantId {
        TenantId::from_uuid(Uuid::parse_str(self.org.as_str().unwrap()).unwrap())
    }
}

struct World {
    test_db: TestDb,
    mailer: Arc<MemoryMailer>,
    app: Router,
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
        World {
            test_db,
            mailer: Arc::new(MemoryMailer::new()),
            app: build_router(state),
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn owner(&self) -> User {
        let owner = User::register(&self.app, "owner@example.com").await;
        let profile = json!({ "version": 1, "profile": {
            "legal_name": "Fictional Seller BV",
            "address": { "street": "Teststraat 1", "postal_code": "1234 AB", "city": "Teststad" },
            "vat_number": "NL123456789B01",
            "coc_number": "12345678",
            "iban": "BE68539007547034",
            "email": "office@example.com",
        }});
        owner
            .go("PUT", "/api/v1/organization/profile", profile)
            .await
            .is(200);
        owner
    }

    async fn days_ago(&self, days: i32) -> String {
        let sql = "SELECT to_char((now() AT TIME ZONE 'Europe/Amsterdam')::date - $1, \
                   'YYYY-MM-DD')";
        let query = sqlx::query_scalar(sql).bind(days);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn overdue_invoice(&self, owner: &User, days: i32) -> Value {
        let client = json!({
            "kind": "company",
            "name": "Fictional Buyer BV",
            "email": "buyer@example.com",
            "payment_term_days": 0,
        });
        let created = owner.go("POST", "/api/v1/clients", client).await;
        let client = created.is(201)["id"].clone();
        let create = json!({ "kind": "invoice", "header": { "client_id": client } });
        let created = owner.go("POST", "/api/v1/documents", create).await;
        let uri = format!(
            "/api/v1/documents/{}",
            created.is(201)["id"].as_str().unwrap()
        );
        let line = json!({ "version": 1, "line": {
            "description": "Fictional design", "quantity": "2", "unit": "hour",
            "unit_price": "50.00", "vat": { "category": "S", "basis_points": 2100 },
        }});
        let added = owner.go("POST", &format!("{uri}/lines"), line).await;
        let date = self.days_ago(days).await;
        let issue = json!({ "version": added.is(201)["version"], "issue_date": date });
        let issued = owner.go("POST", &format!("{uri}/issue"), issue).await;
        issued.is(200).clone()
    }

    async fn stale(&self) {
        let sql = "UPDATE sessions SET authenticated_at = now() - interval '11 minutes'";
        sqlx::query(sql).execute(self.db().pool()).await.unwrap();
    }

    async fn tick(&self) {
        let sender = MailSender::new(
            self.db().clone(),
            self.mailer.clone(),
            "b@example.com".into(),
        );
        let registry = Registry::new(vec![Arc::new(sender)]).unwrap();
        let work = async {
            outbox::route(self.db(), &registry, 50).await.unwrap();
            outbox::deliver(self.db(), &registry, &OutboxSettings::default())
                .await
                .unwrap()
        };
        assert_eq!(timeout(WAIT, work).await.unwrap().delivered, 1);
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn policy(version: &Value, auto_send: bool, level1_days: i32) -> Value {
    json!({
        "expected_version": version,
        "enabled": true,
        "level1_days": level1_days,
        "level2_days": 21,
        "level3_days": 35,
        "min_gap_days": 7,
        "auto_send": auto_send,
    })
}

#[tokio::test]
async fn r6_policy_then_round_then_list_then_send_then_tick_delivers_the_reminder() {
    let w = World::new().await;
    let owner = w.owner().await;
    let initial = owner.go("GET", POLICY, NO).await.is(200).clone();
    assert_eq!(initial["level1_days"], 7);
    assert_eq!(initial["auto_send"], false);
    assert_eq!(initial["auto_send_by"], NO);
    assert_eq!(initial["version"], 1);
    w.stale().await;
    let on = policy(&initial["version"], true, 5);
    owner
        .go("PUT", POLICY, on)
        .await
        .fails(403, "reauth_required");
    let changed = owner.go("PUT", POLICY, policy(&json!(1), false, 5)).await;
    let changed = changed.is(200).clone();
    assert_eq!(
        (changed["level1_days"].clone(), changed["version"].clone()),
        (json!(5), json!(2))
    );
    let invoice = w.overdue_invoice(&owner, 6).await;
    let number = invoice["number"].as_str().unwrap();
    let round = prepare_due(w.db(), owner.tenant()).await.unwrap();
    assert_eq!(round.prepared.len(), 1);
    let listed = owner.go("GET", LIST, NO).await.is(200).clone();
    assert_eq!(listed.as_array().unwrap().len(), 1);
    let reminder = &listed[0];
    assert_eq!(reminder["number"], number);
    assert_eq!(reminder["client_name"], "Fictional Buyer BV");
    assert_eq!(reminder["level"], 1);
    assert_eq!(reminder["status"], "pending");
    assert_eq!(reminder["outstanding"], "121.00");
    assert_eq!(reminder["days_overdue"], 6);
    let pending = owner.go("GET", &format!("{LIST}?status=pending"), NO).await;
    assert_eq!(pending.is(200), &listed);
    let none = owner.go("GET", &format!("{LIST}?status=sent"), NO).await;
    assert_eq!(none.is(200), &json!([]));
    let bad = owner.go("GET", &format!("{LIST}?status=open"), NO).await;
    bad.fails(400, "invalid_status");
    let document = format!(
        "/api/v1/documents/{}/reminders",
        invoice["id"].as_str().unwrap()
    );
    assert_eq!(owner.go("GET", &document, NO).await.is(200), &listed);
    let id = reminder["id"].as_str().unwrap();
    let uri = format!("{LIST}/{id}/send");
    let key = [("idempotency-key", "reminder-send-1")];
    let first = owner.with("POST", &uri, &key, NO).await;
    let sent = first.is(200).clone();
    assert_eq!(sent["reminder"]["status"], "sent");
    assert_eq!(sent["reminder"]["mail_id"], sent["mail"]["id"]);
    assert_eq!(sent["mail"]["to"], json!(["buyer@example.com"]));
    let subject = format!("Herinnering: factuur {number} van Fictional Seller BV");
    assert_eq!(sent["mail"]["subject"], subject.as_str());
    let replay = owner.with("POST", &uri, &key, NO).await;
    assert_eq!(replay.is(200), &sent);
    assert_eq!(replay.headers["idempotent-replayed"], "true");
    w.tick().await;
    let delivered = w.mailer.sent();
    assert_eq!(delivered.len(), 1);
    assert_eq!(delivered[0].subject, subject);
    assert!(delivered[0].text_body.contains("€ 121,00"));
    assert_eq!(delivered[0].attachments.len(), 1);
    let again = owner.go("POST", &uri, NO).await;
    again.fails(409, "reminder_not_pending");
    let dismiss = format!("{LIST}/{id}/dismiss");
    owner
        .go("POST", &dismiss, NO)
        .await
        .fails(409, "reminder_not_pending");
    w.drop().await;
}

#[tokio::test]
async fn r6_read_only_reads_but_cannot_send_or_dismiss() {
    let w = World::new().await;
    let owner = w.owner().await;
    w.overdue_invoice(&owner, 8).await;
    prepare_due(w.db(), owner.tenant()).await.unwrap();
    let reader = owner.join("readonly").await;
    let listed = reader.go("GET", LIST, NO).await.is(200).clone();
    let id = listed[0]["id"].as_str().unwrap();
    reader.go("GET", POLICY, NO).await.is(200);
    let send = format!("{LIST}/{id}/send");
    reader
        .go("POST", &send, NO)
        .await
        .fails(403, "permission_denied");
    let dismiss = format!("{LIST}/{id}/dismiss");
    reader
        .go("POST", &dismiss, NO)
        .await
        .fails(403, "permission_denied");
    let unchanged = policy(&json!(1), false, 7);
    reader
        .go("PUT", POLICY, unchanged)
        .await
        .fails(403, "permission_denied");
    let dismissed = owner.go("POST", &dismiss, NO).await.is(200).clone();
    assert_eq!(dismissed["status"], "dismissed");
    let anonymous = send_anonymous(&w.app).await;
    anonymous.fails(401, "unauthorized");
    let bad = owner.go("POST", &format!("{LIST}/nope/send"), NO).await;
    bad.fails(400, "invalid_id");
    w.drop().await;
}

async fn send_anonymous(app: &Router) -> Reply {
    send(app, "GET", LIST, &[], NO).await
}

#[tokio::test]
async fn r2_a_fresh_session_turns_auto_send_on_for_its_user() {
    let w = World::new().await;
    let owner = w.owner().await;
    let on = owner.go("PUT", POLICY, policy(&json!(1), true, 7)).await;
    let on = on.is(200).clone();
    assert_eq!(on["auto_send"], true);
    let sql = "SELECT id FROM users WHERE email = 'owner@example.com'";
    let user: Uuid = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(on["auto_send_by"], json!(user));
    let stale = owner.go("PUT", POLICY, policy(&json!(1), false, 7)).await;
    stale.fails(409, "stale_version");
    w.drop().await;
}

#[tokio::test]
async fn r7_mcp_lists_the_reminder_tools_and_proposes_their_writes() {
    let w = World::new().await;
    let owner = w.owner().await;
    w.overdue_invoice(&owner, 8).await;
    let tenant = owner.tenant();
    let id = prepare_due(w.db(), tenant).await.unwrap().prepared[0];
    let sql = "SELECT id FROM users WHERE email = 'owner@example.com'";
    let user: Uuid = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    let actor = Actor {
        user_id: UserId::from_uuid(user),
        kind: ActorKind::Human,
    };
    let grant = CreateGrant {
        name: "Fictional agent".into(),
        scopes: vec!["tools:read".into(), "tools:propose".into()],
        tool_allowlist: None,
        expires_in_days: 30,
    };
    let created = execute(w.db(), actor, tenant, MembershipRole::Owner, grant);
    let created = created.await.unwrap();
    let agent = agents::resolve(w.db(), &created.token).await.unwrap();
    let listed = mcp::tools::list(&agent);
    let names: Vec<&str> = listed["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .filter(|name| name.starts_with("reminders."))
        .collect();
    assert_eq!(
        names,
        ["reminders.list", "reminders.send", "reminders.dismiss"]
    );
    let session = mcp::Session {
        db: w.db(),
        principal: &agent,
        server_name: "Test App",
    };
    let params = json!({ "name": "reminders.list", "arguments": { "status": "pending" } });
    let found = mcp::call::call(&session, Some(&params)).await.unwrap();
    assert_eq!(found["isError"], false);
    assert_eq!(found["structuredContent"]["items"][0]["id"], json!(id));
    for tool in ["reminders.send", "reminders.dismiss"] {
        let params = json!({ "name": tool, "arguments": { "reminder_id": id } });
        let result = mcp::call::call(&session, Some(&params)).await.unwrap();
        assert_eq!(result["structuredContent"]["status"], "pending", "{tool}");
        assert_eq!(result["structuredContent"]["approval"], "pending_review");
    }
    let pending = owner.go("GET", LIST, NO).await.is(200).clone();
    assert_eq!(pending[0]["status"], "pending");
    w.drop().await;
}
