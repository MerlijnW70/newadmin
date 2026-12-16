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
}

impl User {
    fn from_reply(app: &Router, reply: &Reply) -> User {
        assert!(reply.status < 300, "{}", reply.text);
        User {
            app: app.clone(),
            cookie: format!("session={}", reply.cookie("session")),
            csrf: reply.cookie("csrf"),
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

async fn setup(owner: &User) -> Value {
    let profile = json!({ "version": 1, "profile": {
        "legal_name": "Seller Test BV",
        "address": { "street": "Teststraat 1", "postal_code": "1234 AB", "city": "Teststad" },
        "vat_number": "NL123456789B01",
        "coc_number": "12345678",
        "iban": iban("ZZZZ0000000001"),
    }});
    let saved = owner.go("PUT", "/api/v1/organization/profile", profile);
    saved.await.is(200);
    let client = json!({ "kind": "company", "name": "Buyer Test BV" });
    let client = owner.go("POST", "/api/v1/clients", client).await;
    client.is(201)["id"].clone()
}

async fn draft(owner: &User, kind: &str, client_id: &Value, optional: bool) -> Value {
    let create = json!({ "kind": kind, "header": { "client_id": client_id } });
    let created = owner.go("POST", DOCUMENTS, create).await;
    let uri = format!("{DOCUMENTS}/{}", created.is(201)["id"].as_str().unwrap());
    let line = json!({ "version": 1, "line": {
        "description": "Work", "quantity": "1", "unit": "piece", "unit_price": "100.00",
        "vat": { "category": "S", "basis_points": 2100 }, "optional": optional,
    }});
    let added = owner.go("POST", &format!("{uri}/lines"), line).await;
    added.is(201).clone()
}

fn path_of(document: &Value) -> String {
    format!("{DOCUMENTS}/{}", document["id"].as_str().unwrap())
}

async fn act(owner: &User, document: &Value, action: &str, body: Value) -> Value {
    let uri = format!("{}/{action}", path_of(document));
    owner.go("POST", &uri, body).await.is(200).clone()
}

#[tokio::test]
async fn e8_invoices_are_credited_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let listed = owner.go("GET", "/api/v1/numbering", NO).await;
    let series = listed.is(200)["series"].clone();
    let year = series[0]["period"].as_str().unwrap();
    assert_eq!(series[2]["kind"], "credit_note");
    assert_eq!(series[2]["template"], "C-{YYYY}-{SEQ:4}");
    assert_eq!(series[2]["next_number"], format!("C-{year}-0001"));
    let next = json!({ "period_date": "2025-06-01", "next": 7 });
    let set = owner
        .go("PUT", "/api/v1/numbering/credit_note/next", next)
        .await;
    assert_eq!(set.is(200)["kind"], "credit_note");
    let client_id = setup(&owner).await;
    let invoice = draft(&owner, "invoice", &client_id, false).await;
    let body = json!({ "version": invoice["version"], "issue_date": "2026-03-02" });
    let invoice = act(&owner, &invoice, "issue", body).await;
    let uri = format!("{}/credit", path_of(&invoice));
    let body = json!({ "version": invoice["version"] });
    let forged = send(&app, "POST", &uri, &owner.cookie, "", body.clone()).await;
    forged.fails(403, "csrf_failed");
    let malformed = owner.go("POST", "/api/v1/documents/nope/credit", body.clone());
    malformed.await.fails(400, "invalid_id");
    let note = owner.go("POST", &uri, body.clone()).await.is(201).clone();
    assert_eq!(note["kind"], "credit_note");
    assert_eq!(note["status"], "draft");
    assert_eq!(note["totals"]["payable"], "-121.00");
    assert_eq!(note["related"]["id"], invoice["id"]);
    assert_eq!(note["related"]["relation"], "credits");
    let body = json!({ "version": note["version"], "issue_date": "2026-03-02" });
    let issued = act(&owner, &note, "issue", body).await;
    assert_eq!(issued["number"], "C-2026-0001");
    let shown = owner
        .go("GET", &path_of(&invoice), NO)
        .await
        .is(200)
        .clone();
    assert_eq!(shown["credited_total"], "-121.00");
    assert_eq!(shown["open_total"], "0.00");
    assert_eq!(shown["credit_notes"][0]["number"], "C-2026-0001");
    let listed = owner
        .go("GET", &format!("{DOCUMENTS}?kind=credit_note"), NO)
        .await;
    let listed = listed.is(200)["documents"].clone();
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["related_document_id"], invoice["id"]);
    let again = owner
        .go("POST", &uri, json!({ "version": invoice["version"] }))
        .await;
    assert_eq!(again.is(201)["kind"], "credit_note");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e8_accepted_quotes_are_converted_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let client_id = setup(&owner).await;
    let quote = draft(&owner, "quote", &client_id, false).await;
    let body = json!({ "version": quote["version"], "issue_date": "2026-03-02" });
    let quote = act(&owner, &quote, "send", body).await;
    let quote = act(
        &owner,
        &quote,
        "accept",
        json!({ "version": quote["version"], "signer_name": "Ann Example", "allow_expired": true }),
    )
    .await;
    let uri = format!("{}/convert", path_of(&quote));
    let body = json!({ "version": quote["version"], "include_optional": [] });
    let forged = send(&app, "POST", &uri, &owner.cookie, "", body.clone()).await;
    forged.fails(403, "csrf_failed");
    let malformed = owner.go("POST", "/api/v1/documents/nope/convert", body.clone());
    malformed.await.fails(400, "invalid_id");
    let other = draft(&owner, "quote", &client_id, true).await;
    let foreign =
        json!({ "version": quote["version"], "include_optional": [other["lines"][0]["id"]] });
    let refused = owner.go("POST", &uri, foreign).await;
    refused.fails(422, "validation_failed");
    assert_eq!(refused.body["error"]["fields"][0]["code"], "unknown_line");
    let invoice = owner.go("POST", &uri, body.clone()).await.is(201).clone();
    assert_eq!(invoice["kind"], "invoice");
    assert_eq!(invoice["status"], "draft");
    assert_eq!(invoice["related"]["id"], quote["id"]);
    assert_eq!(invoice["related"]["relation"], "converted_from");
    assert_eq!(invoice["totals"]["payable"], "121.00");
    let shown = owner.go("GET", &path_of(&quote), NO).await;
    assert_eq!(shown.is(200)["converted_to"]["id"], invoice["id"]);
    let bare = json!({ "version": quote["version"] });
    owner
        .go("POST", &uri, bare)
        .await
        .fails(409, "already_converted");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn credit_notes_stay_within_each_vat_group_and_after_the_invoice_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@example.com").await;
    let client_id = setup(&owner).await;
    let invoice = draft(&owner, "invoice", &client_id, false).await;
    let zero = json!({ "version": invoice["version"], "line": {
        "description": "Export", "quantity": "1", "unit": "piece", "unit_price": "100.00",
        "vat": { "category": "Z", "basis_points": 0 },
    }});
    let lines = format!("{}/lines", path_of(&invoice));
    let invoice = owner.go("POST", &lines, zero).await.is(201).clone();
    let body = json!({ "version": invoice["version"], "issue_date": "2026-03-02" });
    let invoice = act(&owner, &invoice, "issue", body).await;
    assert_eq!(invoice["totals"]["payable"], "221.00");
    let uri = format!("{}/credit", path_of(&invoice));
    let body = json!({ "version": invoice["version"] });
    let note = owner.go("POST", &uri, body).await.is(201).clone();
    let early = json!({ "version": note["version"], "issue_date": "2026-03-01" });
    let refused = owner
        .go("POST", &format!("{}/issue", path_of(&note)), early)
        .await;
    refused.fails(422, "validation_failed");
    let field = &refused.body["error"]["fields"][0];
    assert_eq!(field["field"], "issue_date");
    assert_eq!(field["code"], "credit_before_invoice");
    let line = |index: usize| note["lines"][index]["id"].as_str().unwrap().to_string();
    let first = format!("{}/lines/{}", path_of(&note), line(0));
    let raised = json!({ "version": note["version"], "line": {
        "description": "Design", "quantity": "-1", "unit": "piece", "unit_price": "182.64",
        "vat": { "category": "S", "basis_points": 2100 },
    }});
    let note = owner.go("PUT", &first, raised).await.is(200).clone();
    let second = format!(
        "{}/lines/{}?version={}",
        path_of(&note),
        line(1),
        note["version"]
    );
    let note = owner.go("DELETE", &second, NO).await.is(200).clone();
    assert_eq!(note["totals"]["payable"], "-220.99");
    let body = json!({ "version": note["version"], "issue_date": "2026-03-02" });
    let refused = owner
        .go("POST", &format!("{}/issue", path_of(&note)), body)
        .await;
    refused.fails(409, "credit_exceeds_vat_group");
    test_db.drop_db().await.unwrap();
}
