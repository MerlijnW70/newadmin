#![cfg(test)]

use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, header};
use config::{AppIdentity, Settings};
use db::TestDb;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
const UPLOAD: &str = "/api/v1/inbox/upload";
const INBOX: &str = "/api/v1/inbox";
const PDF: &[u8] = include_bytes!("../../inbox/tests/fixtures/tiny.pdf");

struct Reply {
    status: u16,
    headers: HeaderMap,
    body: Value,
    bytes: Vec<u8>,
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

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }

    fn is(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.text());
        &self.body
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.text());
        assert_eq!(self.body["error"]["code"], code, "{}", self.text());
    }
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Vec<u8>,
) -> Reply {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = builder.body(Body::from(body)).unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let bytes = response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Reply {
        status,
        headers,
        body,
        bytes,
    }
}

struct User {
    app: Router,
    cookie: String,
    csrf: String,
}

impl User {
    fn from_reply(app: &Router, reply: &Reply) -> User {
        assert!(reply.status < 300, "{}", reply.text());
        User {
            app: app.clone(),
            cookie: format!("session={}", reply.cookie("session")),
            csrf: reply.cookie("csrf"),
        }
    }

    async fn json_with(
        &self,
        method: &str,
        uri: &str,
        extra: &[(&str, &str)],
        body: Value,
    ) -> Reply {
        let mut headers = vec![
            ("cookie", self.cookie.as_str()),
            ("x-csrf-token", self.csrf.as_str()),
            ("content-type", "application/json"),
        ];
        headers.extend_from_slice(extra);
        let bytes = if body.is_null() {
            Vec::new()
        } else {
            body.to_string().into_bytes()
        };
        send(&self.app, method, uri, &headers, bytes).await
    }

    async fn json(&self, method: &str, uri: &str, body: Value) -> Reply {
        self.json_with(method, uri, &[], body).await
    }

    async fn upload(&self, name: &str) -> String {
        let headers = [
            ("cookie", self.cookie.as_str()),
            ("x-csrf-token", self.csrf.as_str()),
            ("x-file-name", name),
        ];
        let reply = send(&self.app, "POST", UPLOAD, &headers, PDF.to_vec()).await;
        let id = &reply.is(201)["id"];
        id.as_str().unwrap().to_string()
    }

    async fn put_fields(&self, id: &str, key: &str, fields: Value) -> Reply {
        let uri = format!("{INBOX}/{id}/fields");
        let extra = [("idempotency-key", key)];
        self.json_with("PUT", &uri, &extra, fields).await
    }

    async fn join(&self, role: &str, org: &Value) -> User {
        let email = format!("{role}@example.com");
        let invite = json!({ "email": email, "role": role });
        let invited = self
            .json("POST", "/api/v1/members/invitations", invite)
            .await;
        let token = invited.is(201)["token"].clone();
        let user = register(&self.app, &email, &email).await;
        let accept = json!({ "token": token });
        user.json("POST", "/api/v1/invitations/accept", accept)
            .await
            .is(200);
        let switch = json!({ "organization_id": org });
        let reply = user
            .json("POST", "/api/v1/auth/switch-organization", switch)
            .await;
        User::from_reply(&self.app, &reply)
    }
}

async fn register_reply(app: &Router, email: &str, organization: &str) -> Reply {
    let body = json!({
        "email": email,
        "password": PASSWORD,
        "display_name": email,
        "organization_name": organization,
    });
    let headers = [("content-type", "application/json")];
    let body = body.to_string().into_bytes();
    send(app, "POST", "/api/v1/auth/register", &headers, body).await
}

async fn register(app: &Router, email: &str, organization: &str) -> User {
    let reply = register_reply(app, email, organization).await;
    User::from_reply(app, &reply)
}

async fn owner(app: &Router) -> (User, Value) {
    let reply = register_reply(app, "owner@example.com", "Fictional Buyer").await;
    let org = reply.body["active_organization_id"].clone();
    (User::from_reply(app, &reply), org)
}

async fn world() -> (TestDb, Router) {
    let test_db = TestDb::create().await.unwrap();
    let settings = Settings::from_lookup(&|_| None).unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    let state = AppState::new(identity, settings, Some(test_db.db().clone()));
    let app = build_router(state);
    (test_db, app)
}

fn fields() -> Value {
    json!({
        "kind": "invoice",
        "number": "SUP-2026-0301",
        "issue_date": "2026-06-01",
        "due_date": null,
        "currency": "EUR",
        "supplier_name": "Fictional Paper BV",
        "supplier_vat": null,
        "supplier_coc": null,
        "payee_iban": "FR1420041010050500013M02606",
        "lines": [
            { "description": "Fictional paper", "quantity": "4", "line_extension_cents": 8000 },
        ],
        "line_extension_cents": 8000,
        "tax_exclusive_cents": 8000,
        "tax_cents": 1680,
        "tax_inclusive_cents": 9680,
        "payable_cents": 9680,
    })
}

#[tokio::test]
async fn r4_a_pdf_gets_its_fields_by_hand_and_is_received() {
    let (test_db, app) = world().await;
    let (ann, _) = owner(&app).await;
    let id = ann.upload("scan.pdf").await;
    let recorded = ann.put_fields(&id, "fields-1", fields()).await;
    let recorded = recorded.is(200).clone();
    assert_eq!(recorded["id"], id);
    assert_eq!(recorded["status"], "received");
    assert_eq!(recorded["fields_source"], "manual");
    assert_eq!(recorded["check_failures"], json!([]));
    assert_eq!(recorded["number"], "SUP-2026-0301");
    assert_eq!(recorded["payee_iban"], "FR1420041010050500013M02606");
    assert_eq!(recorded["lines"], fields()["lines"]);
    let detail = ann.json("GET", &format!("{INBOX}/{id}"), Value::Null).await;
    let detail = detail.is(200);
    assert_eq!(detail["status"], "received");
    assert_eq!(detail["fields_source"], "manual");
    assert_eq!(detail, &recorded);
    let list = ann.json("GET", INBOX, Value::Null).await;
    let row = &list.is(200)["documents"][0];
    assert_eq!(row["fields_source"], "manual");
    assert_eq!(row["status"], "received");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_e2_a_replay_repeats_and_a_second_entry_conflicts() {
    let (test_db, app) = world().await;
    let (ann, _) = owner(&app).await;
    let id = ann.upload("scan.pdf").await;
    let first = ann.put_fields(&id, "fields-1", fields()).await;
    let first = first.is(200).clone();
    let replay = ann.put_fields(&id, "fields-1", fields()).await;
    assert_eq!(replay.is(200), &first);
    assert_eq!(replay.headers["idempotent-replayed"], "true");
    let again = ann.put_fields(&id, "fields-2", fields()).await;
    again.fails(409, "inbox_fields_not_pending");
    let mut changed = fields();
    changed["number"] = json!("SUP-2026-0302");
    let reused = ann.put_fields(&id, "fields-1", changed).await;
    reused.fails(422, "idempotency_key_reused");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_read_only_members_and_missing_csrf_are_refused() {
    let (test_db, app) = world().await;
    let (ann, org) = owner(&app).await;
    let id = ann.upload("scan.pdf").await;
    let reader = ann.join("readonly", &org).await;
    let denied = reader.put_fields(&id, "reader-1", fields()).await;
    denied.fails(403, "permission_denied");
    let uri = format!("{INBOX}/{id}/fields");
    let no_csrf = [
        ("cookie", ann.cookie.as_str()),
        ("content-type", "application/json"),
    ];
    let body = fields().to_string().into_bytes();
    let refused = send(&app, "PUT", &uri, &no_csrf, body).await;
    refused.fails(403, "csrf_failed");
    let detail = ann.json("GET", &format!("{INBOX}/{id}"), Value::Null).await;
    assert_eq!(detail.is(200)["status"], "pending_extraction");
    assert_eq!(detail.body["fields_source"], Value::Null);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_r4_invalid_fields_answer_with_field_errors() {
    let (test_db, app) = world().await;
    let (ann, _) = owner(&app).await;
    let id = ann.upload("scan.pdf").await;
    let mut bad = fields();
    bad["currency"] = json!("euro");
    bad["lines"][0]["quantity"] = json!("four");
    let refused = ann.put_fields(&id, "bad-1", bad).await;
    refused.fails(422, "validation_failed");
    let errors = refused.body["error"]["fields"].as_array().unwrap();
    let named: Vec<&Value> = errors.iter().map(|error| &error["field"]).collect();
    assert_eq!(named, [&json!("currency"), &json!("lines[0].quantity")]);
    let missing = ann
        .put_fields("00000000-0000-0000-0000-000000000000", "gone-1", fields())
        .await;
    missing.fails(404, "not_found");
    test_db.drop_db().await.unwrap();
}
