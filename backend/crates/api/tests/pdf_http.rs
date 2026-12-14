#![cfg(test)]

use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, header};
use config::{AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
const DOCUMENTS: &str = "/api/v1/documents";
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
    headers: HeaderMap,
    body: Value,
    text: String,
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

    fn is(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.text);
        &self.body
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.text);
        assert_eq!(self.body["error"]["code"], code, "{}", self.text);
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(|value| value.to_str().unwrap())
    }
}

struct User {
    app: Router,
    cookie: String,
    csrf: String,
    id: Value,
    org: Value,
}

impl User {
    fn from_reply(app: &Router, reply: &Reply) -> User {
        assert!(reply.status < 300, "{}", reply.text);
        User {
            app: app.clone(),
            cookie: format!("session={}", reply.cookie("session")),
            csrf: reply.cookie("csrf"),
            id: reply.body["account"]["user"]["id"].clone(),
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
        let reply = send(app, "POST", "/api/v1/auth/register", "", "", body).await;
        User::from_reply(app, &reply)
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        send(&self.app, method, uri, &self.cookie, &self.csrf, body).await
    }

    async fn join(&self, role: &str) -> User {
        let email = format!("{role}@x.test");
        let invite = json!({ "email": email, "role": role });
        let invited = self.go("POST", "/api/v1/members/invitations", invite).await;
        let token = invited.is(201)["token"].clone();
        let user = User::register(&self.app, &email).await;
        let accept = json!({ "token": token });
        let accepted = user.go("POST", "/api/v1/invitations/accept", accept).await;
        accepted.is(200);
        let switch = json!({ "organization_id": self.org });
        let reply = user
            .go("POST", "/api/v1/auth/switch-organization", switch)
            .await;
        User::from_reply(&self.app, &reply)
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
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8_lossy(&bytes).to_string();
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    Reply {
        status,
        headers,
        body,
        text,
        bytes: bytes.to_vec(),
    }
}

fn iban() -> String {
    let bban = "ZZZZ0123456789";
    let digit = |c: char| c.to_digit(36).map(|value| value.to_string()).unwrap();
    let digits: String = format!("{bban}NL00").chars().map(digit).collect();
    let rest = digits
        .bytes()
        .fold(0, |rest, digit| (rest * 10 + u64::from(digit - b'0')) % 97);
    format!("NL{:02}{bban}", 98 - rest)
}

async fn setup(owner: &User, client: Value) -> Value {
    let profile = json!({ "version": 1, "profile": {
        "legal_name": "Seller Test BV",
        "address": { "street": "Teststraat 1", "postal_code": "1234 AB", "city": "Teststad" },
        "vat_number": "NL123456789B01",
        "coc_number": "12345678",
        "iban": iban(),
    }});
    let saved = owner.go("PUT", "/api/v1/organization/profile", profile);
    saved.await.is(200);
    let client = owner.go("POST", "/api/v1/clients", client).await;
    client.is(201)["id"].clone()
}

async fn draft(owner: &User, kind: &str, header: Value) -> Value {
    let create = json!({ "kind": kind, "header": header });
    let created = owner.go("POST", DOCUMENTS, create).await;
    let uri = format!("{DOCUMENTS}/{}", created.is(201)["id"].as_str().unwrap());
    let line = json!({ "version": 1, "line": {
        "description": "Work & <more>", "quantity": "2", "unit": "hour", "unit_price": "50.00",
        "vat": { "category": "S", "basis_points": 2100 },
    }});
    let added = owner.go("POST", &format!("{uri}/lines"), line).await;
    added.is(201).clone()
}

fn path_of(document: &Value) -> String {
    format!("{DOCUMENTS}/{}", document["id"].as_str().unwrap())
}

async fn issue(owner: &User, document: &Value) -> Value {
    let body = json!({ "version": document["version"], "issue_date": "2026-03-02" });
    let uri = format!("{}/issue", path_of(document));
    owner.go("POST", &uri, body).await.is(200).clone()
}

async fn pdf(user: &User, document: &Value) -> Reply {
    user.go("GET", &format!("{}/pdf", path_of(document)), NO)
        .await
}

fn extract(bytes: &[u8]) -> String {
    let document = lopdf::Document::load_mem(bytes).unwrap();
    let pages: Vec<u32> = document.get_pages().keys().copied().collect();
    document.extract_text(&pages).unwrap()
}

fn short(document: &Value) -> String {
    document["id"].as_str().unwrap().chars().take(8).collect()
}

async fn rename_seller(owner: &User, name: &str) {
    let current = owner.go("GET", "/api/v1/organization/profile", NO).await;
    let current = current.is(200).clone();
    let profile = json!({ "version": current["version"], "profile": {
        "legal_name": name,
        "address": current["address"],
        "vat_number": current["vat_number"],
        "coc_number": current["coc_number"],
        "iban": iban(),
    }});
    let saved = owner.go("PUT", "/api/v1/organization/profile", profile);
    saved.await.is(200);
}

#[tokio::test]
async fn e3_e8_drafts_preview_and_issued_documents_keep_their_snapshot() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let company = json!({ "kind": "company", "name": "Buyer Test BV" });
    let client_id = setup(&owner, company).await;
    let invoice = draft(&owner, "invoice", json!({ "client_id": client_id })).await;
    let reply = pdf(&owner, &invoice).await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("content-type"), Some("application/pdf"));
    let name = format!("attachment; filename=\"concept-{}.pdf\"", short(&invoice));
    assert_eq!(reply.header("content-disposition"), Some(name.as_str()));
    assert_eq!(reply.header("x-pdf-text-substituted"), None);
    assert!(reply.bytes.starts_with(b"%PDF-"));
    let text = extract(&reply.bytes);
    for part in [
        "Factuur",
        "CONCEPT",
        "Seller Test BV",
        "Buyer Test BV",
        "Work & <more>",
    ] {
        assert!(text.contains(part), "{part} in {text}");
    }
    rename_seller(&owner, "Seller Renamed BV").await;
    let text = extract(&pdf(&owner, &invoice).await.bytes);
    assert!(text.contains("Seller Renamed BV"), "{text}");
    let issued = issue(&owner, &invoice).await;
    rename_seller(&owner, "Seller Later BV").await;
    let reply = pdf(&owner, &issued).await;
    assert_eq!(reply.status, 200);
    let disposition = "attachment; filename=\"F-2026-0001.pdf\"";
    assert_eq!(reply.header("content-disposition"), Some(disposition));
    let text = extract(&reply.bytes);
    assert!(text.contains("Seller Renamed BV"), "{text}");
    assert!(!text.contains("Seller Later BV"));
    assert!(!text.contains("CONCEPT"));
    assert!(text.contains("F-2026-0001"));
    let header = json!({ "client_id": client_id, "locale": "en" });
    let quote = draft(&owner, "quote", header).await;
    let reply = pdf(&owner, &quote).await;
    let name = format!("attachment; filename=\"draft-{}.pdf\"", short(&quote));
    assert_eq!(reply.header("content-disposition"), Some(name.as_str()));
    let text = extract(&reply.bytes);
    for part in ["Quote", "DRAFT", "Seller Later BV", "hour"] {
        assert!(text.contains(part), "{part} in {text}");
    }
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e7_e8_substitution_tenants_and_permissions() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let person = json!({ "kind": "person", "name": "Łukasz Test" });
    let client_id = setup(&owner, person).await;
    let invoice = draft(&owner, "invoice", json!({ "client_id": client_id })).await;
    let invoice = issue(&owner, &invoice).await;
    let reply = pdf(&owner, &invoice).await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("x-pdf-text-substituted"), Some("true"));
    assert!(extract(&reply.bytes).contains("Lukasz Test"));
    let stranger = User::register(&app, "eve@x.test").await;
    pdf(&stranger, &invoice).await.fails(404, "not_found");
    let reader = owner.join("readonly").await;
    assert_eq!(pdf(&reader, &invoice).await.status, 200);
    let member = format!("/api/v1/members/{}", reader.id.as_str().unwrap());
    owner.go("DELETE", &member, NO).await.is(204);
    pdf(&reader, &invoice).await.fails(403, "forbidden");
    let uri = format!("{}/pdf", path_of(&invoice));
    let anonymous = send(&app, "GET", &uri, "", "", NO).await;
    anonymous.fails(401, "unauthorized");
    let missing = format!("{DOCUMENTS}/00000000-0000-0000-0000-000000000000/pdf");
    owner.go("GET", &missing, NO).await.fails(404, "not_found");
    let malformed = owner.go("GET", &format!("{DOCUMENTS}/nope/pdf"), NO).await;
    malformed.fails(400, "invalid_id");
    test_db.drop_db().await.unwrap();
}
