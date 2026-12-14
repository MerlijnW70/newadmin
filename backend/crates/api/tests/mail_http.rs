#![cfg(test)]

use std::sync::Arc;
use std::time::Duration;

use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, header};
use config::{AppIdentity, OutboxSettings, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use mail::MailSender;
use mail::templates::DISCLOSURE_NL;
use mail_transport::MemoryMailer;
use outbox::Registry;
use serde_json::{Value, json};
use tokio::time::timeout;
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
const NO: Value = Value::Null;
const WAIT: Duration = Duration::from_secs(30);
const FROM: &str = "billing@example.com";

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

    async fn client(&self, body: Value) -> String {
        let created = self.go("POST", "/api/v1/clients", body).await;
        created.is(201)["id"].as_str().unwrap().to_string()
    }

    async fn issued_invoice(&self, client: &str) -> (String, Value) {
        let create = json!({ "kind": "invoice", "header": { "client_id": client } });
        let created = self.go("POST", "/api/v1/documents", create).await;
        let uri = format!(
            "/api/v1/documents/{}",
            created.is(201)["id"].as_str().unwrap()
        );
        let line = json!({ "version": 1, "line": {
            "description": "Fictional design", "quantity": "2", "unit": "hour",
            "unit_price": "50.00", "vat": { "category": "S", "basis_points": 2100 },
        }});
        let added = self.go("POST", &format!("{uri}/lines"), line).await;
        let issue = json!({ "version": added.is(201)["version"], "issue_date": "2026-03-02" });
        let issued = self.go("POST", &format!("{uri}/issue"), issue).await;
        (uri, issued.is(200).clone())
    }

    async fn sent_quote(&self, client: &str) -> String {
        let create = json!({ "kind": "quote", "header": { "client_id": client } });
        let created = self.go("POST", "/api/v1/documents", create).await;
        let uri = format!(
            "/api/v1/documents/{}",
            created.is(201)["id"].as_str().unwrap()
        );
        let line = json!({ "version": 1, "line": {
            "description": "Fictional design", "quantity": "2", "unit": "hour",
            "unit_price": "50.00", "vat": { "category": "S", "basis_points": 2100 },
        }});
        let added = self.go("POST", &format!("{uri}/lines"), line).await;
        let send = json!({ "version": added.is(201)["version"], "issue_date": "2026-03-02" });
        self.go("POST", &format!("{uri}/send"), send).await.is(200);
        uri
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

    async fn tick(&self) {
        let sender = MailSender::new(self.db().clone(), self.mailer.clone(), FROM.into());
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

fn company(coc: Option<&str>) -> Value {
    json!({
        "kind": "company",
        "name": "Fictional Buyer BV",
        "coc_number": coc,
        "email": "buyer@example.com",
    })
}

fn expected_body(number: &str) -> String {
    format!(
        "Beste Fictional Buyer BV,\n\nHierbij ontvang je factuur {number} van € 121,00. \
         Graag ontvangen we je betaling uiterlijk {}.\n\nMet vriendelijke groet,\n\
         Fictional Seller BV",
        "1 april 2026"
    )
}

#[tokio::test]
async fn r8_draft_then_post_then_tick_then_get_shows_sent_and_replays_idempotently() {
    let w = World::new().await;
    let owner = w.owner().await;
    let client = owner.client(company(Some("87654321"))).await;
    let (uri, issued) = owner.issued_invoice(&client).await;
    let number = issued["number"].as_str().unwrap();
    let mail = format!("{uri}/mail");
    let draft = owner.go("GET", &format!("{mail}/draft"), NO).await;
    let draft = draft.is(200).clone();
    let due = issued["due_date"].as_str().unwrap();
    assert_eq!(due, "2026-04-01");
    let expected = json!({
        "to": ["buyer@example.com"],
        "subject": format!("Factuur {number} van Fictional Seller BV"),
        "body": expected_body(number),
        "attach_pdf": true,
        "attach_ubl": true,
    });
    assert_eq!(draft, expected);
    assert_eq!(owner.go("GET", &mail, NO).await.is(200), &json!([]));
    let key = [("idempotency-key", "mail-send-1")];
    let first = owner.with("POST", &mail, &key, draft.clone()).await;
    let queued = first.is(201).clone();
    assert_eq!(queued["status"], "queued");
    assert_eq!(queued["to"], json!(["buyer@example.com"]));
    assert_eq!(queued["cc"], json!([]));
    assert_eq!(queued["ai_drafted"], false);
    assert_eq!(queued["attempts"], 0);
    assert!(queued.get("body").is_none());
    let files: Vec<&str> = queued["attachments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["file_name"].as_str().unwrap())
        .collect();
    assert_eq!(files, [format!("{number}.pdf"), format!("{number}.xml")]);
    assert!(queued["attachments"][0]["size"].as_i64().unwrap() > 0);
    let replay = owner.with("POST", &mail, &key, draft.clone()).await;
    assert_eq!(replay.is(201), &queued);
    assert_eq!(replay.headers["idempotent-replayed"], "true");
    w.tick().await;
    let listed = owner.go("GET", &mail, NO).await;
    let listed = listed.is(200).as_array().unwrap().clone();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], queued["id"]);
    assert_eq!(listed[0]["status"], "sent");
    assert_eq!(listed[0]["attempts"], 1);
    let message = format!("{}@example.com", queued["id"].as_str().unwrap());
    assert_eq!(listed[0]["message_id"], message.as_str());
    assert!(listed[0]["sent_at"].is_string());
    let sent = w.mailer.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].text_body, expected_body(number));
    let second = owner.go("POST", &mail, draft).await.is(201).clone();
    let listed = owner.go("GET", &mail, NO).await;
    assert_eq!(listed.is(200)[0]["id"], second["id"]);
    w.drop().await;
}

#[tokio::test]
async fn r8_the_draft_offers_ubl_only_when_it_can_be_used() {
    let w = World::new().await;
    let owner = w.owner().await;
    let bare = owner.client(company(None)).await;
    let (uri, _) = owner.issued_invoice(&bare).await;
    let draft = owner.go("GET", &format!("{uri}/mail/draft"), NO).await;
    assert_eq!(draft.is(200)["attach_ubl"], false);
    let client = owner.client(company(Some("87654321"))).await;
    let quote = owner.sent_quote(&client).await;
    let draft = owner.go("GET", &format!("{quote}/mail/draft"), NO).await;
    let draft = draft.is(200).clone();
    assert_eq!(
        (draft["attach_pdf"].clone(), draft["attach_ubl"].clone()),
        (json!(true), json!(false))
    );
    assert!(draft["subject"].as_str().unwrap().starts_with("Offerte "));
    let create = json!({ "kind": "invoice", "header": { "client_id": client } });
    let created = owner.go("POST", "/api/v1/documents", create).await;
    let open = format!(
        "/api/v1/documents/{}/mail",
        created.is(201)["id"].as_str().unwrap()
    );
    let refused = owner.go("GET", &format!("{open}/draft"), NO).await;
    refused.fails(409, "mail_document_not_sendable");
    let missing = "/api/v1/documents/00000000-0000-0000-0000-000000000000/mail";
    owner.go("GET", missing, NO).await.fails(404, "not_found");
    let draft_path = format!("{missing}/draft");
    owner
        .go("GET", &draft_path, NO)
        .await
        .fails(404, "not_found");
    let bad = "/api/v1/documents/nope/mail";
    owner.go("GET", bad, NO).await.fails(400, "invalid_id");
    owner
        .go("GET", &format!("{bad}/draft"), NO)
        .await
        .fails(400, "invalid_id");
    w.drop().await;
}

#[tokio::test]
async fn r8_the_read_only_role_reads_but_cannot_send() {
    let w = World::new().await;
    let owner = w.owner().await;
    let client = owner.client(company(Some("87654321"))).await;
    let (uri, _) = owner.issued_invoice(&client).await;
    let mail = format!("{uri}/mail");
    let reader = owner.join("readonly").await;
    let draft = reader.go("GET", &format!("{mail}/draft"), NO).await;
    let draft = draft.is(200).clone();
    reader
        .go("POST", &mail, draft.clone())
        .await
        .fails(403, "permission_denied");
    assert_eq!(reader.go("GET", &mail, NO).await.is(200), &json!([]));
    let anonymous = send(&w.app, "GET", &mail, &[], NO).await;
    anonymous.fails(401, "unauthorized");
    let stranger = User::register(&w.app, "stranger@example.com").await;
    stranger.go("GET", &mail, NO).await.fails(404, "not_found");
    stranger
        .go("POST", &mail, draft)
        .await
        .fails(404, "not_found");
    w.drop().await;
}

#[tokio::test]
async fn r5_a_send_applied_from_a_proposal_carries_the_disclosure() {
    let w = World::new().await;
    let owner = w.owner().await;
    let client = owner.client(company(Some("87654321"))).await;
    let (uri, issued) = owner.issued_invoice(&client).await;
    let mail = format!("{uri}/mail");
    let mut input = owner
        .go("GET", &format!("{mail}/draft"), NO)
        .await
        .is(200)
        .clone();
    input["document_id"] = issued["id"].clone();
    let step = json!({ "tool": "mail.send_document", "input": input });
    let body = json!({ "summary": "Mail the invoice", "steps": [step] });
    let created = owner.go("POST", "/api/v1/ai/proposals", body).await;
    let created = created.is(201).clone();
    assert_eq!(created["status"], "pending");
    let apply = format!(
        "/api/v1/ai/proposals/{}/apply",
        created["id"].as_str().unwrap()
    );
    let version = json!({ "expected_version": created["version"] });
    let applied = owner.go("POST", &apply, version).await;
    assert_eq!(applied.is(200)["status"], "applied");
    let listed = owner.go("GET", &mail, NO).await;
    let listed = listed.is(200).clone();
    assert_eq!(listed[0]["ai_drafted"], true);
    w.tick().await;
    let sent = w.mailer.sent();
    let number = issued["number"].as_str().unwrap();

    let expected = format!("{}\n\n{DISCLOSURE_NL}", expected_body(number));
    assert_eq!(sent[0].text_body, expected);
    w.drop().await;
}
