#![cfg(test)]

use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use config::{AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use kernel::TenantId;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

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
    async fn register(app: &Router, email: &str) -> User {
        let body = json!({
            "email": email,
            "password": PASSWORD,
            "display_name": email,
            "organization_name": email,
        });
        let reply = send(app, "POST", "/api/v1/auth/register", "", "", body).await;
        assert!(reply.status < 300, "{}", reply.text);
        User {
            app: app.clone(),
            cookie: format!("session={}", reply.cookie("session")),
            csrf: reply.cookie("csrf"),
            org: reply.body["active_organization_id"].clone(),
        }
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        send(&self.app, method, uri, &self.cookie, &self.csrf, body).await
    }

    fn tenant(&self) -> TenantId {
        TenantId::from_uuid(Uuid::parse_str(self.org.as_str().unwrap()).unwrap())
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

fn profile() -> Value {
    json!({ "version": 1, "profile": {
        "legal_name": "Seller Test BV",
        "address": { "street": "Teststraat 1", "postal_code": "1234 AB", "city": "Teststad" },
        "vat_number": "NL123456789B01",
        "coc_number": "12345678",
    }})
}

fn item(description: &str, quantity: &str, price: &str) -> Value {
    json!({
        "description": description, "quantity": quantity, "unit": "piece",
        "unit_price": price, "vat": { "category": "S", "basis_points": 2100 },
    })
}

async fn sent_quote(owner: &User, issue_date: Option<&str>) -> Value {
    let saved = owner.go("PUT", "/api/v1/organization/profile", profile());
    saved.await.is(200);
    let client = json!({ "kind": "company", "name": "Buyer Test BV" });
    let client = owner.go("POST", "/api/v1/clients", client).await;
    let client_id = client.is(201)["id"].clone();
    let create = json!({ "kind": "quote", "header": { "client_id": client_id } });
    let created = owner.go("POST", DOCUMENTS, create).await;
    let uri = format!("{DOCUMENTS}/{}", created.is(201)["id"].as_str().unwrap());
    let mut flyers = item("Flyers", "250", "1.00");
    flyers["tiers"] = json!([
        { "from_quantity": "500", "unit_price": "0.80" },
        { "from_quantity": "1000", "unit_price": "0.60" },
    ]);
    let mut design = item("Design", "1", "50.00");
    design["optional"] = json!(true);
    let mut version = 1;
    for line in [flyers, design] {
        let body = json!({ "version": version, "line": line });
        let added = owner.go("POST", &format!("{uri}/lines"), body).await;
        version = added.is(201)["version"].as_i64().unwrap();
    }
    let body = json!({ "version": version, "issue_date": issue_date });
    owner
        .go("POST", &format!("{uri}/send"), body)
        .await
        .is(200)
        .clone()
}

fn path_of(document: &Value) -> String {
    format!("{DOCUMENTS}/{}", document["id"].as_str().unwrap())
}

#[tokio::test]
async fn the_accept_route_records_and_shows_what_the_client_chose() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@example.com").await;
    let quote = sent_quote(&owner, None).await;
    let uri = format!("{}/accept", path_of(&quote));
    let (flyers, design) = (&quote["lines"][0]["id"], &quote["lines"][1]["id"]);
    let nameless = json!({ "version": quote["version"], "signer_name": " " });
    let refused = owner.go("POST", &uri, nameless).await;
    refused.fails(422, "validation_failed");
    let fields = &refused.body["error"]["fields"];
    assert_eq!(fields[0]["field"], "signer_name", "{}", refused.text);
    assert_eq!(
        fields[0]["code"], "signer_name_required",
        "{}",
        refused.text
    );
    let missing = json!({ "version": quote["version"] });
    let missing = owner.go("POST", &uri, missing).await;
    assert_eq!(missing.status, 422, "{}", missing.text);
    let body = json!({
        "version": quote["version"],
        "signer_name": " Bea Example ",
        "signer_email": "bea@example.com",
        "include_optional": [design],
        "quantities": [{ "line_id": flyers, "quantity": "1000" }],
    });
    let accepted = owner.go("POST", &uri, body).await.is(200).clone();
    assert_eq!(accepted["status"], "accepted");
    let acceptance = &accepted["acceptance"];
    assert_eq!(acceptance["signer_name"], "Bea Example");
    assert_eq!(acceptance["signer_email"], "bea@example.com");
    assert_eq!(acceptance["channel"], "manual");
    assert_eq!(acceptance["included_optional"], json!([design]));
    let quantities = json!([{ "line_id": flyers, "quantity": "1000" }]);
    assert_eq!(acceptance["quantities"], quantities);
    assert_eq!(acceptance["totals"]["tax_exclusive"], "650.00");
    assert_eq!(acceptance["totals"]["payable"], "786.50");
    assert_eq!(acceptance["totals"]["optional_net"], "0.00");
    assert!(acceptance["recorded_by"].is_string(), "{acceptance}");
    let shown = owner.go("GET", &path_of(&quote), NO).await;
    assert_eq!(shown.is(200)["acceptance"], *acceptance);
    let trail = format!(
        "/api/v1/audit/subjects/document/{}",
        quote["id"].as_str().unwrap()
    );
    let trail = owner.go("GET", &trail, NO).await;
    let entries = trail.is(200)["entries"].as_array().unwrap().clone();
    let entry = entries
        .iter()
        .find(|entry| entry["command"] == "documents.accept_quote" && entry["outcome"] == "ok")
        .unwrap();
    assert_eq!(entry["input"]["input"]["signer_name"], " Bea Example ");
    assert_eq!(entry["input"]["input"]["signer_email"], "bea@example.com");
    assert_eq!(entry["input"]["input"]["include_optional"], json!([design]));
    let again = json!({ "version": accepted["version"], "signer_name": "Bea Example" });
    owner
        .go("POST", &uri, again)
        .await
        .fails(409, "invalid_transition");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn other_tenants_cannot_accept_or_read_the_acceptance() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let owner = User::register(&app, "ann@example.com").await;
    let stranger = User::register(&app, "carl@example.com").await;
    let quote = sent_quote(&owner, None).await;
    let uri = format!("{}/accept", path_of(&quote));
    let body = json!({ "version": quote["version"], "signer_name": "Bea Example" });
    let foreign = stranger.go("POST", &uri, body.clone()).await;
    foreign.fails(404, "not_found");
    let accepted = owner.go("POST", &uri, body).await.is(200).clone();
    assert_eq!(accepted["acceptance"]["signer_name"], "Bea Example");
    let hidden = stranger.go("GET", &path_of(&quote), NO).await;
    hidden.fails(404, "not_found");
    let count = "SELECT count(*) FROM quote_acceptances";
    for (user, expected) in [(&owner, 1), (&stranger, 0)] {
        let mut tx = db.tenant_tx(user.tenant()).await.unwrap();
        let found: i64 = sqlx::query_scalar(count)
            .fetch_one(tx.conn())
            .await
            .unwrap();
        assert_eq!(found, expected);
    }
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn expired_quotes_are_accepted_only_when_allowed() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@example.com").await;
    let quote = sent_quote(&owner, Some("2026-03-02")).await;
    assert_eq!(quote["valid_until"], "2026-04-01");
    let uri = format!("{}/accept", path_of(&quote));
    let body = json!({ "version": quote["version"], "signer_name": "Bea Example" });
    owner
        .go("POST", &uri, body)
        .await
        .fails(409, "quote_expired");
    let shown = owner.go("GET", &path_of(&quote), NO).await;
    assert_eq!(shown.is(200)["status"], "sent");
    assert_eq!(shown.body.get("acceptance"), None);
    let body = json!({
        "version": quote["version"],
        "signer_name": "Bea Example",
        "allow_expired": true,
    });
    let accepted = owner.go("POST", &uri, body).await.is(200).clone();
    assert_eq!(accepted["acceptance"]["totals"]["payable"], "302.50");
    test_db.drop_db().await.unwrap();
}
