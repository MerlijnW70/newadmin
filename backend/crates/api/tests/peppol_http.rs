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
use outbox::Registry;
use peppol::{
    ApError, CREDIT_NOTE_DOCUMENT_TYPE, INVOICE_DOCUMENT_TYPE, MemoryAccessPoint, ParticipantId,
    PeppolSender,
};
use serde_json::{Value, json};
use tokio::time::timeout;
use tower::ServiceExt;

const AP_BUSY: kernel::Code = kernel::Code::new("ap_busy");
const AP_DOWN: kernel::Code = kernel::Code::new("ap_down");

const PASSWORD: &str = "correct horse battery";
const NO: Value = Value::Null;
const WAIT: Duration = Duration::from_secs(30);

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

    async fn lookup(&self, client: &str) -> Value {
        let reply = self
            .go("GET", &format!("/api/v1/clients/{client}/peppol"), NO)
            .await;
        reply.is(200).clone()
    }
}

struct World {
    test_db: TestDb,
    access_point: Arc<MemoryAccessPoint>,
    app: Router,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let access_point = Arc::new(MemoryAccessPoint::new());
        let settings = Settings::from_lookup(&|_| None).unwrap();
        let identity = AppIdentity {
            name: "Test App".into(),
            slug: "test-app".into(),
        };
        let state = AppState::new(identity, settings, Some(test_db.db().clone()))
            .with_peppol(access_point.clone());
        let app = build_router(state);
        World {
            test_db,
            access_point,
            app,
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
        }});
        owner
            .go("PUT", "/api/v1/organization/profile", profile)
            .await
            .is(200);
        owner
    }

    async fn tick(&self) {
        let sender = PeppolSender::new(self.db().clone(), self.access_point.clone());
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

fn company(coc: &str) -> Value {
    json!({ "kind": "company", "name": "Fictional Buyer BV", "coc_number": coc })
}

#[tokio::test]
async fn r7_post_then_tick_then_get_shows_sent_and_replays_idempotently() {
    let w = World::new().await;
    let owner = w.owner().await;
    let client = owner.client(company("87654321")).await;
    let receiver = ParticipantId::parse("0106:87654321").unwrap();
    w.access_point.register(&receiver, &[INVOICE_DOCUMENT_TYPE]);
    let (uri, _) = owner.issued_invoice(&client).await;
    let peppol = format!("{uri}/peppol");
    owner.go("GET", &peppol, NO).await.is(200);
    assert_eq!(owner.go("GET", &peppol, NO).await.body, json!([]));
    let key = [("idempotency-key", "peppol-send-1")];
    let first = owner.with("POST", &peppol, &key, NO).await;
    let queued = first.is(201).clone();
    assert_eq!(queued["status"], "queued");
    assert_eq!(queued["receiver"], "iso6523-actorid-upis::0106:87654321");
    assert_eq!(queued["document_type"], INVOICE_DOCUMENT_TYPE);
    assert_eq!(queued["attempts"], 0);
    let replay = owner.with("POST", &peppol, &key, NO).await;
    assert_eq!(replay.is(201), &queued);
    assert_eq!(replay.headers["idempotent-replayed"], "true");
    owner
        .go("POST", &peppol, NO)
        .await
        .fails(409, "peppol_already_sent");
    w.tick().await;
    let listed = owner.go("GET", &peppol, NO).await;
    let listed = listed.is(200).as_array().unwrap().clone();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], queued["id"]);
    assert_eq!(listed[0]["status"], "sent");
    assert_eq!(listed[0]["attempts"], 1);
    let message = format!("memory-{}", queued["id"].as_str().unwrap());
    assert_eq!(listed[0]["message_id"], message.as_str());
    assert!(listed[0]["sent_at"].is_string());
    assert_eq!(w.access_point.sent().len(), 1);
    let missing = "/api/v1/documents/00000000-0000-0000-0000-000000000000/peppol";
    owner.go("GET", missing, NO).await.fails(404, "not_found");
    owner.go("POST", missing, NO).await.fails(404, "not_found");
    owner
        .go("GET", "/api/v1/documents/nope/peppol", NO)
        .await
        .fails(400, "invalid_id");
    owner
        .go("POST", "/api/v1/documents/nope/peppol", NO)
        .await
        .fails(400, "invalid_id");
    w.drop().await;
}

#[tokio::test]
async fn r7_the_read_only_role_reads_but_cannot_send() {
    let w = World::new().await;
    let owner = w.owner().await;
    let client = owner.client(company("87654321")).await;
    let (uri, _) = owner.issued_invoice(&client).await;
    let peppol = format!("{uri}/peppol");
    let reader = owner.join("readonly").await;
    reader
        .go("POST", &peppol, NO)
        .await
        .fails(403, "permission_denied");
    assert_eq!(reader.go("GET", &peppol, NO).await.is(200), &json!([]));
    assert_eq!(
        reader.lookup(&client).await["reachability"],
        "not_registered"
    );
    let anonymous = send(&w.app, "GET", &peppol, &[], NO).await;
    anonymous.fails(401, "unauthorized");
    let stranger = User::register(&w.app, "stranger@example.com").await;
    stranger
        .go("GET", &peppol, NO)
        .await
        .fails(404, "not_found");
    let other = format!("/api/v1/clients/{client}/peppol");
    stranger.go("GET", &other, NO).await.fails(404, "not_found");
    w.drop().await;
}

#[tokio::test]
async fn r7_the_client_lookup_has_three_outcomes() {
    let w = World::new().await;
    let owner = w.owner().await;
    let listed = owner.client(company("87654321")).await;
    let unlisted = owner.client(company("11223344")).await;
    let bare = owner
        .client(json!({ "kind": "company", "name": "Fictional Bare BV" }))
        .await;
    let vat =
        json!({ "kind": "company", "name": "Fictional Vat BV", "vat_number": "NL987654321B02" });
    let by_vat = owner.client(vat).await;
    let receiver = ParticipantId::parse("0106:87654321").unwrap();
    let both = [INVOICE_DOCUMENT_TYPE, CREDIT_NOTE_DOCUMENT_TYPE];
    w.access_point.register(&receiver, &both);
    let expected = json!({
        "participant": "iso6523-actorid-upis::0106:87654321",
        "reachability": "reachable",
        "document_types": both,
    });
    assert_eq!(owner.lookup(&listed).await, expected);
    let expected = json!({
        "participant": "iso6523-actorid-upis::0106:11223344",
        "reachability": "not_registered",
        "document_types": [],
    });
    assert_eq!(owner.lookup(&unlisted).await, expected);
    let by_vat = owner.lookup(&by_vat).await;
    assert_eq!(
        by_vat["participant"],
        "iso6523-actorid-upis::9944:NL987654321B02"
    );
    let unknown = json!({ "participant": null, "reachability": "unknown", "document_types": [] });
    assert_eq!(owner.lookup(&bare).await, unknown);
    for error in [ApError::Retryable(AP_BUSY), ApError::Permanent(AP_DOWN)] {
        w.access_point.fail_lookup(error);
        let failed = owner.lookup(&listed).await;
        assert_eq!(failed["reachability"], "unknown");
        assert_eq!(failed["document_types"], json!([]));
        assert_eq!(failed["participant"], "iso6523-actorid-upis::0106:87654321");
    }
    w.access_point.hang_lookups();
    let started = std::time::Instant::now();
    let hung = owner.lookup(&listed).await;
    assert_eq!(hung["reachability"], "unknown");
    assert!(started.elapsed() >= Duration::from_secs(5));
    owner
        .go("GET", "/api/v1/clients/nope/peppol", NO)
        .await
        .fails(400, "invalid_id");
    w.drop().await;
}
