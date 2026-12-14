#![cfg(test)]

use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, header};
use config::{AppIdentity, Settings};
use db::TestDb;
use http_body_util::BodyExt;
use peppol::{InboundMessage, MemoryAccessPoint, poll_once};
use serde_json::{Value, json};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
const UPLOAD: &str = "/api/v1/inbox/upload";
const INBOX: &str = "/api/v1/inbox";
const LIMIT: usize = 10 * 1024 * 1024;
const INVOICE_XML: &str = include_str!("../../inbox/tests/fixtures/supplier-invoice.xml");
const PDF: &[u8] = include_bytes!("../../inbox/tests/fixtures/tiny.pdf");
const PNG: &[u8] = include_bytes!("../../inbox/tests/fixtures/tiny.png");
const JPEG: &[u8] = include_bytes!("../../inbox/tests/fixtures/tiny.jpg");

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

    fn header(&self, name: &str) -> &str {
        self.headers[name].to_str().unwrap()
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

    async fn json(&self, method: &str, uri: &str, body: Value) -> Reply {
        let headers = [
            ("cookie", self.cookie.as_str()),
            ("x-csrf-token", self.csrf.as_str()),
            ("content-type", "application/json"),
        ];
        let bytes = if body.is_null() {
            Vec::new()
        } else {
            body.to_string().into_bytes()
        };
        send(&self.app, method, uri, &headers, bytes).await
    }

    async fn upload_with(&self, extra: &[(&str, &str)], bytes: &[u8]) -> Reply {
        let mut headers = vec![
            ("cookie", self.cookie.as_str()),
            ("x-csrf-token", self.csrf.as_str()),
        ];
        headers.extend_from_slice(extra);
        send(&self.app, "POST", UPLOAD, &headers, bytes.to_vec()).await
    }

    async fn upload(&self, name: &str, bytes: &[u8]) -> Reply {
        self.upload_with(&[("x-file-name", name)], bytes).await
    }

    async fn join(&self, role: &str, org: &Value) -> User {
        let email = format!("{role}@example.com");
        let invite = json!({ "email": email, "role": role });
        let invited = self
            .json("POST", "/api/v1/members/invitations", invite)
            .await;
        let token = invited.is(201)["token"].clone();
        let user = register(&self.app, &email).await;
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

async fn register(app: &Router, email: &str) -> User {
    let body = json!({
        "email": email,
        "password": PASSWORD,
        "display_name": email,
        "organization_name": email,
    });
    let headers = [("content-type", "application/json")];
    let reply = send(
        app,
        "POST",
        "/api/v1/auth/register",
        &headers,
        body.to_string().into_bytes(),
    )
    .await;
    User::from_reply(app, &reply)
}

async fn owner(app: &Router) -> (User, Value) {
    let body = json!({
        "email": "owner@example.com",
        "password": PASSWORD,
        "display_name": "Owner",
        "organization_name": "Fictional Buyer",
    });
    let headers = [("content-type", "application/json")];
    let reply = send(
        app,
        "POST",
        "/api/v1/auth/register",
        &headers,
        body.to_string().into_bytes(),
    )
    .await;
    let org = reply.body["active_organization_id"].clone();
    let user = User::from_reply(app, &reply);
    let profile = json!({ "version": 1, "profile": {
        "legal_name": "Fictional Buyer BV",
        "address": { "street": "Teststraat 1", "postal_code": "1234 AB", "city": "Teststad" },
        "coc_number": "12345678",
    }});
    user.json("PUT", "/api/v1/organization/profile", profile)
        .await
        .is(200);
    (user, org)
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

#[tokio::test]
async fn r3_each_type_is_uploaded_whatever_its_content_type_header() {
    let (test_db, app) = world().await;
    let (ann, _) = owner(&app).await;
    let xml = ann
        .upload_with(
            &[
                ("x-file-name", "invoice.xml"),
                ("content-type", "image/png"),
            ],
            INVOICE_XML.as_bytes(),
        )
        .await;
    let xml = xml.is(201);
    assert_eq!(xml["status"], "received");
    assert_eq!(xml["source"], "upload");
    assert_eq!(xml["content_type"], "application/xml");
    assert_eq!(xml["file_name"], "invoice.xml");
    assert_eq!(xml["size"], INVOICE_XML.len());
    assert_eq!(xml["check_failures"], json!([]));
    assert_eq!(xml["number"], "SUP-2026-0101");
    let cases = [
        ("scan.pdf", PDF, "application/pdf", "application/xml"),
        ("photo.png", PNG, "image/png", "application/pdf"),
        ("photo.jpg", JPEG, "image/jpeg", "text/html"),
    ];
    for (name, bytes, sniffed, lying) in cases {
        let reply = ann
            .upload_with(&[("x-file-name", name), ("content-type", lying)], bytes)
            .await;
        let stored = reply.is(201);
        assert_eq!(stored["status"], "pending_extraction");
        assert_eq!(stored["content_type"], sniffed);
        assert_eq!(stored["file_name"], name);
        assert_eq!(stored["size"], bytes.len());
    }
    let pending = ann
        .json(
            "GET",
            &format!("{INBOX}?status=pending_extraction"),
            Value::Null,
        )
        .await;
    let pending = pending.is(200)["documents"].as_array().unwrap().clone();
    assert_eq!(pending.len(), 3);
    assert!(
        pending
            .iter()
            .all(|row| row["status"] == "pending_extraction")
    );
    assert!(pending.iter().all(|row| row["source"] == "upload"));
    let renamed = ann.upload("again.pdf", PDF).await;
    renamed.fails(409, "inbox_duplicate");
    let first = pending
        .iter()
        .find(|row| row["file_name"] == "scan.pdf")
        .unwrap();
    let id = first["id"].as_str().unwrap();
    assert!(
        renamed.body["error"]["message"]
            .as_str()
            .unwrap()
            .contains(id)
    );
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_limits_types_and_names_are_enforced() {
    let (test_db, app) = world().await;
    let (ann, _) = owner(&app).await;
    let mut big = PDF.to_vec();
    big.resize(LIMIT + 1, b' ');
    ann.upload("big.pdf", &big)
        .await
        .fails(413, "payload_too_large");
    big.truncate(LIMIT);
    ann.upload("big.pdf", &big).await.is(201);
    let text = ann.upload("notes.txt", b"Fictional notes").await;
    text.fails(415, "inbox_file_type_unsupported");
    ann.upload("empty.pdf", b"")
        .await
        .fails(400, "inbox_file_empty");
    ann.upload("", PNG)
        .await
        .fails(400, "inbox_file_name_missing");
    ann.upload_with(&[], PNG)
        .await
        .fails(400, "inbox_file_name_missing");
    let no_csrf = [("cookie", ann.cookie.as_str()), ("x-file-name", "a.png")];
    let refused = send(&app, "POST", UPLOAD, &no_csrf, PNG.to_vec()).await;
    refused.fails(403, "csrf_failed");
    let anonymous = send(
        &app,
        "POST",
        UPLOAD,
        &[("x-file-name", "a.png")],
        PNG.to_vec(),
    )
    .await;
    anonymous.fails(401, "unauthorized");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_e1_e2_the_download_can_never_run_as_a_page() {
    let (test_db, app) = world().await;
    let (ann, _) = owner(&app).await;
    let mut polyglot = PDF.to_vec();
    polyglot.extend_from_slice(b"<html><script>alert(1)</script></html>");
    let name = "..%2F..%2Fr%C3%A9sum%22e.pdf";
    let stored = ann.upload(name, &polyglot).await.is(201).clone();
    assert_eq!(stored["file_name"], "résum\"e.pdf");
    let id = stored["id"].as_str().unwrap();
    let file = ann
        .json("GET", &format!("{INBOX}/{id}/file"), Value::Null)
        .await;
    assert_eq!(file.status, 200);
    assert_eq!(file.bytes, polyglot);
    assert_eq!(file.header("content-type"), "application/pdf");
    assert_eq!(
        file.header("content-disposition"),
        "attachment; filename=\"r_sum_e.pdf\""
    );
    assert_eq!(file.header("x-content-type-options"), "nosniff");
    let policy = "default-src 'none'; frame-ancestors 'none'; sandbox";
    assert_eq!(file.header("content-security-policy"), policy);
    let raw = ann
        .json("GET", &format!("{INBOX}/{id}/raw"), Value::Null)
        .await;
    raw.fails(404, "not_found");
    let xml = ann
        .upload("C:\\x\\invoice.xml", INVOICE_XML.as_bytes())
        .await;
    let xml = xml.is(201).clone();
    assert_eq!(xml["file_name"], "invoice.xml");
    let xml_id = xml["id"].as_str().unwrap();
    let file = ann
        .json("GET", &format!("{INBOX}/{xml_id}/file"), Value::Null)
        .await;
    assert_eq!(file.bytes, INVOICE_XML.as_bytes());
    assert_eq!(file.header("content-type"), "application/xml");
    let raw = ann
        .json("GET", &format!("{INBOX}/{xml_id}/raw"), Value::Null)
        .await;
    assert_eq!(raw.bytes, INVOICE_XML.as_bytes());
    let memory = MemoryAccessPoint::new();
    memory.receive(InboundMessage {
        message_id: "peppol-1".into(),
        ubl: INVOICE_XML.into(),
    });
    poll_once(test_db.db(), &memory, 10).await.unwrap();
    let page = ann.json("GET", INBOX, Value::Null).await.is(200).clone();
    let documents = page["documents"].as_array().unwrap();
    let peppol = documents
        .iter()
        .find(|row| row["source"] == "peppol")
        .unwrap();
    let peppol_id = peppol["id"].as_str().unwrap();
    let missing = ann
        .json("GET", &format!("{INBOX}/{peppol_id}/file"), Value::Null)
        .await;
    missing.fails(404, "not_found");
    let unknown = "00000000-0000-0000-0000-000000000000";
    let unknown = ann
        .json("GET", &format!("{INBOX}/{unknown}/file"), Value::Null)
        .await;
    unknown.fails(404, "not_found");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_read_only_members_download_but_never_upload() {
    let (test_db, app) = world().await;
    let (ann, org) = owner(&app).await;
    let stored = ann.upload("scan.pdf", PDF).await.is(201).clone();
    let reader = ann.join("readonly", &org).await;
    reader
        .upload("photo.png", PNG)
        .await
        .fails(403, "permission_denied");
    let id = stored["id"].as_str().unwrap();
    let file = reader
        .json("GET", &format!("{INBOX}/{id}/file"), Value::Null)
        .await;
    assert_eq!((file.status, file.bytes.as_slice()), (200, PDF));
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_an_idempotent_replay_stores_once() {
    let (test_db, app) = world().await;
    let (ann, _) = owner(&app).await;
    let key = [("x-file-name", "scan.pdf"), ("idempotency-key", "upload-1")];
    let first = ann.upload_with(&key, PDF).await;
    let id = first.is(201)["id"].clone();
    let again = ann.upload_with(&key, PDF).await;
    assert_eq!(again.is(201)["id"], id);
    assert_eq!(again.header("idempotent-replayed"), "true");
    let page = ann.json("GET", INBOX, Value::Null).await.is(200).clone();
    assert_eq!(page["documents"].as_array().unwrap().len(), 1);
    test_db.drop_db().await.unwrap();
}
