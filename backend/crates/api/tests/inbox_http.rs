#![cfg(test)]

use std::time::Duration;

use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, header};
use config::{AppIdentity, Settings};
use db::TestDb;
use http_body_util::BodyExt;
use peppol::{InboundMessage, MemoryAccessPoint, poll_once};
use serde_json::{Value, json};
use tokio::time::timeout;
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
const NO: Value = Value::Null;
const WAIT: Duration = Duration::from_secs(30);
const INBOX: &str = "/api/v1/inbox";
const INVOICE_XML: &str = include_str!("../../inbox/tests/fixtures/supplier-invoice.xml");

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

    async fn register(app: &Router, email: &str, coc: &str) -> User {
        let body = json!({
            "email": email,
            "password": PASSWORD,
            "display_name": email,
            "organization_name": email,
        });
        let reply = send(app, "POST", "/api/v1/auth/register", &[], body).await;
        let user = User::from_reply(app, &reply);
        let profile = json!({ "version": 1, "profile": {
            "legal_name": "Fictional Buyer BV",
            "address": { "street": "Teststraat 1", "postal_code": "1234 AB", "city": "Teststad" },
            "coc_number": coc,
        }});
        let updated = user.go("PUT", "/api/v1/organization/profile", profile);
        updated.await.is(200);
        user
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        let headers = [
            ("cookie", self.cookie.as_str()),
            ("x-csrf-token", self.csrf.as_str()),
        ];
        send(&self.app, method, uri, &headers, body).await
    }

    async fn join(&self, role: &str) -> User {
        let email = format!("{role}@example.com");
        let invite = json!({ "email": email, "role": role });
        let invited = self.go("POST", "/api/v1/members/invitations", invite).await;
        let token = invited.is(201)["token"].clone();
        let body = json!({
            "email": email,
            "password": PASSWORD,
            "display_name": email,
            "organization_name": email,
        });
        let registered = send(&self.app, "POST", "/api/v1/auth/register", &[], body).await;
        let user = User::from_reply(&self.app, &registered);
        let accept = json!({ "token": token });
        user.go("POST", "/api/v1/invitations/accept", accept)
            .await
            .is(200);
        let switch = json!({ "organization_id": self.org });
        let reply = user
            .go("POST", "/api/v1/auth/switch-organization", switch)
            .await;
        User::from_reply(&self.app, &reply)
    }

    async fn ids(&self, uri: &str) -> Vec<Value> {
        let reply = self.go("GET", uri, NO).await;
        let documents = reply.is(200)["documents"].as_array().unwrap().clone();
        documents.iter().map(|row| row["id"].clone()).collect()
    }
}

struct World {
    test_db: TestDb,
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
            app: build_router(state),
            test_db,
        }
    }

    async fn deliver(&self, messages: &[(&str, &str)]) {
        let memory = MemoryAccessPoint::new();
        for (id, ubl) in messages {
            memory.receive(InboundMessage {
                message_id: id.to_string(),
                ubl: ubl.to_string(),
            });
        }
        let polled = timeout(WAIT, poll_once(self.test_db.db(), &memory, 10)).await;
        assert_eq!(polled.unwrap().unwrap().len(), messages.len());
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn broken() -> String {
    INVOICE_XML.replacen(
        ">303.11</cbc:PayableAmount>",
        ">303.111</cbc:PayableAmount>",
        1,
    )
}

#[tokio::test]
async fn r7_list_filter_detail_and_raw_headers() {
    let w = World::new().await;
    let owner = User::register(&w.app, "owner@example.com", "12345678").await;
    let broken = broken();
    w.deliver(&[("good.xml", INVOICE_XML), ("bad.xml", &broken)])
        .await;
    let page = owner.go("GET", INBOX, NO).await.is(200).clone();
    let documents = page["documents"].as_array().unwrap();
    assert_eq!(documents.len(), 2);
    assert_eq!(documents[0]["status"], "invalid");
    assert_eq!(documents[0]["error_code"], "inbox_amount_invalid");
    assert_eq!(documents[1]["status"], "received");
    assert_eq!(documents[1]["supplier_name"], "Fictional Supplier BV");
    assert_eq!(documents[1]["check_failures"], json!([]));
    assert_eq!(documents[1]["source"], "peppol");
    assert_eq!(documents[1]["content_type"], NO);
    assert_eq!(documents[1]["file_name"], NO);
    assert_eq!(documents[1]["size"], INVOICE_XML.len());
    assert_eq!(documents[0]["size"], broken.len());
    assert!(!page.to_string().contains("\"raw\""));
    let (bad, good) = (documents[0]["id"].clone(), documents[1]["id"].clone());
    let invalid = owner.ids(&format!("{INBOX}?status=invalid")).await;
    assert_eq!(invalid, std::slice::from_ref(&bad));
    let received = owner.ids(&format!("{INBOX}?status=received")).await;
    assert_eq!(received, std::slice::from_ref(&good));
    let pending = owner
        .ids(&format!("{INBOX}?status=pending_extraction"))
        .await;
    assert_eq!(pending, Vec::<Value>::new());
    let unknown = owner.go("GET", &format!("{INBOX}?status=booked"), NO).await;
    assert_eq!(unknown.status, 400, "{}", unknown.text);
    let first = owner.go("GET", &format!("{INBOX}?limit=1"), NO).await;
    let cursor = first.is(200)["next_cursor"].as_str().unwrap().to_string();
    let rest = owner.ids(&format!("{INBOX}?limit=1&cursor={cursor}")).await;
    assert_eq!(rest, std::slice::from_ref(&good));
    let good_id = good.as_str().unwrap();
    let detail = owner.go("GET", &format!("{INBOX}/{good_id}"), NO).await;
    let detail = detail.is(200);
    assert_eq!(detail["external_id"], "good.xml");
    assert_eq!(detail["number"], "SUP-2026-0101");
    assert_eq!(detail["due_date"], "2026-04-01");
    assert_eq!(detail["sender_scheme"], "9925");
    assert_eq!(detail["payee_iban"], "BE68539007547034");
    assert_eq!(detail["tax_cents"], 5261);
    assert_eq!(detail["source"], "peppol");
    assert_eq!(detail["content_type"], NO);
    assert_eq!(detail["file_name"], NO);
    assert_eq!(detail["size"], INVOICE_XML.len());
    let line = json!({ "description": "Fictional consulting", "quantity": "2", "line_extension_cents": 20000 });
    assert_eq!(detail["lines"][0], line);
    assert!(detail.get("raw").is_none());
    let raw = owner.go("GET", &format!("{INBOX}/{good_id}/raw"), NO).await;
    assert_eq!(raw.status, 200);
    assert_eq!(raw.text, INVOICE_XML);
    assert_eq!(
        raw.headers[header::CONTENT_TYPE],
        "application/xml; charset=utf-8"
    );
    let disposition = format!("attachment; filename=\"inbox-{good_id}.xml\"");
    assert_eq!(
        raw.headers[header::CONTENT_DISPOSITION],
        disposition.as_str()
    );
    assert_eq!(raw.headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    owner
        .go("GET", &format!("{INBOX}/{good_id}/file"), NO)
        .await
        .fails(404, "not_found");
    let missing = "00000000-0000-0000-0000-000000000000";
    owner
        .go("GET", &format!("{INBOX}/{missing}"), NO)
        .await
        .fails(404, "not_found");
    owner
        .go("GET", &format!("{INBOX}/{missing}/raw"), NO)
        .await
        .fails(404, "not_found");
    owner
        .go("GET", &format!("{INBOX}/nope"), NO)
        .await
        .fails(400, "invalid_id");
    owner
        .go("GET", &format!("{INBOX}/nope/raw"), NO)
        .await
        .fails(400, "invalid_id");
    w.drop().await;
}

#[tokio::test]
async fn r7_e2_tenants_only_see_their_own_inbox() {
    let w = World::new().await;
    let owner = User::register(&w.app, "owner@example.com", "12345678").await;
    let other = User::register(&w.app, "other@example.com", "87654321").await;
    let for_other = INVOICE_XML.replacen(
        ">12345678</cbc:EndpointID>",
        ">87654321</cbc:EndpointID>",
        1,
    );
    w.deliver(&[("mine.xml", INVOICE_XML), ("theirs.xml", &for_other)])
        .await;
    let mine = owner.ids(INBOX).await;
    let theirs = other.ids(INBOX).await;
    assert_eq!((mine.len(), theirs.len()), (1, 1));
    assert_ne!(mine, theirs);
    let id = mine[0].as_str().unwrap();
    other
        .go("GET", &format!("{INBOX}/{id}"), NO)
        .await
        .fails(404, "not_found");
    other
        .go("GET", &format!("{INBOX}/{id}/raw"), NO)
        .await
        .fails(404, "not_found");
    w.drop().await;
}

#[tokio::test]
async fn r7_the_read_only_role_reads_the_inbox() {
    let w = World::new().await;
    let owner = User::register(&w.app, "owner@example.com", "12345678").await;
    w.deliver(&[("good.xml", INVOICE_XML)]).await;
    let reader = owner.join("readonly").await;
    let ids = reader.ids(INBOX).await;
    assert_eq!(ids.len(), 1);
    let id = ids[0].as_str().unwrap();
    reader.go("GET", &format!("{INBOX}/{id}"), NO).await.is(200);
    let raw = reader.go("GET", &format!("{INBOX}/{id}/raw"), NO).await;
    assert_eq!(raw.status, 200);
    let anonymous = send(&w.app, "GET", INBOX, &[], NO).await;
    anonymous.fails(401, "unauthorized");
    let anonymous = send(&w.app, "GET", &format!("{INBOX}/{id}/raw"), &[], NO).await;
    anonymous.fails(401, "unauthorized");
    w.drop().await;
}
