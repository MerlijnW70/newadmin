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

    fn is(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.text);
        &self.body
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.text);
        assert_eq!(self.body["error"]["code"], code, "{}", self.text);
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

fn numeric(text: &str) -> String {
    let digit = |c: char| match c {
        '0'..='9' => c.to_string(),
        _ => (u32::from(c) - u32::from('A') + 10).to_string(),
    };
    text.chars().map(digit).collect()
}

fn iban(bban: &str) -> String {
    let digits = numeric(&format!("{bban}NL00"));
    let rest = digits
        .bytes()
        .fold(0, |rest, digit| (rest * 10 + u64::from(digit - b'0')) % 97);
    format!("NL{:02}{bban}", 98 - rest)
}

fn profile(with_iban: bool) -> Value {
    json!({ "version": 1, "profile": {
        "legal_name": "Seller Test BV",
        "address": { "street": "Teststraat 1", "postal_code": "1234 AB", "city": "Teststad" },
        "vat_number": "NL123456789B01",
        "coc_number": "12345678",
        "iban": with_iban.then(|| iban("ZZZZ0000000001")),
    }})
}

async fn draft(owner: &User, kind: &str, client_id: &Value) -> (String, i64) {
    let create = json!({ "kind": kind, "header": { "client_id": client_id } });
    let created = owner.go("POST", DOCUMENTS, create).await;
    let uri = format!("{DOCUMENTS}/{}", created.is(201)["id"].as_str().unwrap());
    let line = json!({ "version": 1, "line": {
        "description": "Work", "quantity": "1", "unit": "piece", "unit_price": "100.00",
        "vat": { "category": "S", "basis_points": 2100 },
    }});
    let added = owner.go("POST", &format!("{uri}/lines"), line).await;
    let version = added.is(201)["version"].as_i64().unwrap();
    (uri, version)
}

async fn setup(owner: &User, with_iban: bool) -> Value {
    let saved = owner.go("PUT", "/api/v1/organization/profile", profile(with_iban));
    saved.await.is(200);
    let client = json!({ "kind": "company", "name": "Buyer Test BV" });
    let client = owner.go("POST", "/api/v1/clients", client).await;
    client.is(201)["id"].clone()
}

#[tokio::test]
async fn e9_owner_issues_an_invoice_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let client_id = setup(&owner, true).await;
    let (uri, version) = draft(&owner, "invoice", &client_id).await;
    let issue = format!("{uri}/issue");
    let body = json!({ "version": version, "issue_date": "2026-03-02" });
    let forged = send(&app, "POST", &issue, &owner.cookie, "", body.clone()).await;
    forged.fails(403, "csrf_failed");
    let member = owner.join("member").await;
    member
        .go("POST", &issue, body.clone())
        .await
        .fails(403, "permission_denied");
    let bad = json!({ "version": version });
    let malformed = owner.go("POST", "/api/v1/documents/nope/issue", bad).await;
    malformed.fails(400, "invalid_id");
    let issued = owner.go("POST", &issue, body.clone()).await.is(200).clone();
    assert_eq!(issued["number"], "F-2026-0001");
    assert_eq!(issued["status"], "issued");
    assert_eq!(issued["issue_date"], "2026-03-02");
    assert_eq!(issued["due_date"], "2026-04-01");
    assert_eq!(issued["totals"]["payable"], "121.00");
    assert_eq!(issued["seller"]["legal_name"], "Seller Test BV");
    assert_eq!(issued["buyer"]["name"], "Buyer Test BV");
    assert_eq!(owner.go("GET", &uri, NO).await.is(200), &issued);
    let again = json!({ "version": issued["version"], "issue_date": "2026-03-02" });
    let again = owner.go("POST", &issue, again).await;
    again.fails(409, "not_editable");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e9_quotes_are_sent_and_decided_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let client_id = setup(&owner, false).await;
    let (uri, version) = draft(&owner, "quote", &client_id).await;
    let body = json!({ "version": version, "issue_date": "2026-03-02", "valid_days": 14 });
    let send_uri = format!("{uri}/send");
    let forged = send(&app, "POST", &send_uri, &owner.cookie, "", body.clone()).await;
    forged.fails(403, "csrf_failed");
    let sent = owner.go("POST", &send_uri, body).await;
    let sent = sent.is(200).clone();
    assert_eq!(sent["number"], "O-2026-0001");
    assert_eq!(sent["status"], "sent");
    assert_eq!(sent["valid_until"], "2026-03-16");
    assert_eq!(sent["seller"]["iban"], Value::Null);
    let decision = json!({ "version": sent["version"], "signer_name": "Ann Example",
                           "allow_expired": true });
    let accepted = owner
        .go("POST", &format!("{uri}/accept"), decision.clone())
        .await;
    assert_eq!(accepted.is(200)["status"], "accepted");
    let declined = owner.go("POST", &format!("{uri}/decline"), decision).await;
    declined.fails(409, "stale_version");
    let latest = json!({ "version": sent["version"].as_i64().unwrap() + 1 });
    let declined = owner.go("POST", &format!("{uri}/decline"), latest).await;
    declined.fails(409, "invalid_transition");
    let (other, version) = draft(&owner, "quote", &client_id).await;
    let body = json!({ "version": version, "issue_date": "2026-03-02" });
    let sent = owner.go("POST", &format!("{other}/send"), body).await;
    let decision = json!({ "version": sent.is(200)["version"] });
    let declined = owner
        .go("POST", &format!("{other}/decline"), decision)
        .await;
    assert_eq!(declined.is(200)["status"], "declined");
    let bad = json!({ "version": 1, "signer_name": "Ann Example" });
    for action in ["send", "accept", "decline"] {
        let uri = format!("{DOCUMENTS}/nope/{action}");
        owner
            .go("POST", &uri, bad.clone())
            .await
            .fails(400, "invalid_id");
    }
    test_db.drop_db().await.unwrap();
}
