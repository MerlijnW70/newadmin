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
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    Reply {
        status,
        headers,
        body,
        text,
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

async fn ubl(user: &User, document: &Value) -> Reply {
    user.go("GET", &format!("{}/ubl", path_of(document)), NO)
        .await
}

#[tokio::test]
async fn e4_e7_issued_documents_download_as_ubl() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let company = json!({ "kind": "company", "name": "Buyer Test BV", "coc_number": "87654321" });
    let client_id = setup(&owner, company).await;
    let long = json!({ "client_id": client_id, "buyer_reference": "r".repeat(201) });
    let refused = owner.go(
        "POST",
        DOCUMENTS,
        json!({ "kind": "invoice", "header": long }),
    );
    let refused = refused.await;
    refused.fails(422, "validation_failed");
    assert_eq!(
        refused.body["error"]["fields"][0]["field"],
        "buyer_reference"
    );
    let header = json!({ "client_id": client_id, "buyer_reference": " PO-1 " });
    let invoice = draft(&owner, "invoice", header).await;
    assert_eq!(invoice["buyer_reference"], "PO-1");
    ubl(&owner, &invoice)
        .await
        .fails(409, "not_exportable_status");
    let header = json!({ "client_id": client_id, "buyer_reference": "PO-778" });
    let update = json!({ "version": invoice["version"], "header": header });
    let updated = owner.go("PUT", &path_of(&invoice), update).await;
    assert_eq!(updated.is(200)["buyer_reference"], "PO-778");
    let invoice = issue(&owner, &updated.body).await;
    let shown = owner.go("GET", &path_of(&invoice), NO).await;
    assert_eq!(shown.is(200)["buyer_reference"], "PO-778");
    let reply = ubl(&owner, &invoice).await;
    reply.is(200);
    assert_eq!(
        reply.header("content-type"),
        Some("application/xml; charset=utf-8")
    );
    let disposition = "attachment; filename=\"F-2026-0001.xml\"";
    assert_eq!(reply.header("content-disposition"), Some(disposition));
    assert_eq!(reply.header("x-buyer-reference-fallback"), None);
    assert_eq!(reply.header("x-peppol-endpoint-missing"), None);
    assert!(
        reply
            .text
            .starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Invoice ")
    );
    assert!(
        reply
            .text
            .contains("<cbc:BuyerReference>PO-778</cbc:BuyerReference>")
    );
    assert!(!reply.text.contains("AllowanceTotalAmount"));
    assert!(!reply.text.contains("cac:AllowanceCharge"));
    assert!(
        reply.text.contains(&format!("<cbc:ID>{}</cbc:ID>", iban())),
        "{}",
        reply.text
    );
    assert!(
        reply
            .text
            .contains("<cbc:Name>Work &amp; &lt;more&gt;</cbc:Name>")
    );
    let again = json!({ "version": invoice["version"], "header": header });
    let edited = owner.go("PUT", &path_of(&invoice), again).await;
    edited.fails(409, "not_editable");
    let credit = json!({ "version": invoice["version"] });
    let uri = format!("{}/credit", path_of(&invoice));
    let note = owner.go("POST", &uri, credit).await.is(201).clone();
    let note = issue(&owner, &note).await;
    assert_eq!(note["related"]["issue_date"], "2026-03-02");
    let reply = ubl(&owner, &note).await;
    reply.is(200);
    assert_eq!(reply.header("x-buyer-reference-fallback"), Some("true"));
    assert!(reply.text.contains("<CreditNote "));
    let billing = "<cac:InvoiceDocumentReference>\n      <cbc:ID>F-2026-0001</cbc:ID>\n      <cbc:IssueDate>2026-03-02</cbc:IssueDate>";
    assert!(reply.text.contains(billing), "{}", reply.text);
    assert!(
        reply
            .text
            .contains("<cbc:PayableAmount currencyID=\"EUR\">121.00</cbc:PayableAmount>")
    );
    let quote = draft(&owner, "quote", json!({ "client_id": client_id })).await;
    ubl(&owner, &quote).await.fails(409, "not_exportable_kind");
    let missing = format!("{DOCUMENTS}/00000000-0000-0000-0000-000000000000/ubl");
    owner.go("GET", &missing, NO).await.fails(404, "not_found");
    let malformed = owner.go("GET", &format!("{DOCUMENTS}/nope/ubl"), NO).await;
    malformed.fails(400, "invalid_id");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e5_e7_consumers_numbers_tenants_and_permissions() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let person = json!({ "kind": "person", "name": "Jan Test" });
    let client_id = setup(&owner, person).await;
    let change = json!({ "version": 0, "template": "F/{YYYY}/{SEQ:4}", "reset": "yearly" });
    let saved = owner.go("PUT", "/api/v1/numbering/invoice", change).await;
    saved.is(200);
    let invoice = draft(&owner, "invoice", json!({ "client_id": client_id })).await;
    assert_eq!(invoice["buyer_reference"], NO);
    let invoice = issue(&owner, &invoice).await;
    assert_eq!(invoice["number"], "F/2026/0001");
    let reply = ubl(&owner, &invoice).await;
    reply.is(200);
    let disposition = "attachment; filename=\"F_2026_0001.xml\"";
    assert_eq!(reply.header("content-disposition"), Some(disposition));
    assert_eq!(reply.header("x-buyer-reference-fallback"), Some("true"));
    assert_eq!(reply.header("x-peppol-endpoint-missing"), Some("true"));
    assert!(
        reply
            .text
            .contains("<cbc:BuyerReference>F/2026/0001</cbc:BuyerReference>")
    );
    let customer = reply
        .text
        .split("<cac:AccountingCustomerParty>")
        .nth(1)
        .unwrap();
    let customer = customer
        .split("</cac:AccountingCustomerParty>")
        .next()
        .unwrap();
    assert!(!customer.contains("EndpointID"));
    assert!(!customer.contains("PartyTaxScheme"));
    assert!(customer.contains("<cbc:RegistrationName>Jan Test</cbc:RegistrationName>"));
    let stranger = User::register(&app, "eve@x.test").await;
    ubl(&stranger, &invoice).await.fails(404, "not_found");
    let reader = owner.join("readonly").await;
    ubl(&reader, &invoice).await.is(200);
    let member = format!("/api/v1/members/{}", reader.id.as_str().unwrap());
    owner.go("DELETE", &member, NO).await.is(204);
    ubl(&reader, &invoice).await.fails(403, "forbidden");
    let uri = format!("{}/ubl", path_of(&invoice));
    let anonymous = send(&app, "GET", &uri, "", "", NO).await;
    anonymous.fails(401, "unauthorized");
    test_db.drop_db().await.unwrap();
}
