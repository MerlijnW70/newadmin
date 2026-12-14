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
const CLIENTS: &str = "/api/v1/clients";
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

fn line(description: &str, quantity: &str, price: &str) -> Value {
    json!({
        "description": description,
        "quantity": quantity,
        "unit": "hour",
        "unit_price": price,
        "vat": { "category": "S", "basis_points": 2100 },
    })
}

fn order(body: &Value) -> Vec<(Value, Value)> {
    let lines = body["lines"].as_array().unwrap();
    let pairs = lines
        .iter()
        .map(|l| (l["position"].clone(), l["description"].clone()));
    pairs.collect()
}

async fn setup(owner: &User) -> (String, Value) {
    let client = owner
        .go(
            "POST",
            CLIENTS,
            json!({ "kind": "company", "name": "Acme" }),
        )
        .await;
    let client_id = client.is(201)["id"].clone();
    let create = json!({ "kind": "quote", "header": { "client_id": client_id } });
    let created = owner.go("POST", DOCUMENTS, create).await;
    let body = created.is(201).clone();
    let uri = format!("{DOCUMENTS}/{}", body["id"].as_str().unwrap());
    (uri, client_id)
}

#[tokio::test]
async fn e9_owner_edits_a_document_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let (uri, client_id) = setup(&owner).await;
    let created = owner.go("GET", &uri, NO).await.is(200).clone();
    assert_eq!(created["version"], 1);
    assert_eq!(created["locale"], "nl");
    assert_eq!(created["totals"]["payable"], "0.00");
    let lines = format!("{uri}/lines");
    let first = json!({ "version": 1, "line": line("Design", "2", "50.00") });
    let added = owner.go("POST", &lines, first).await.is(201).clone();
    assert_eq!(added["version"], 2);
    assert_eq!(added["totals"]["payable"], "121.00");
    let second = json!({ "version": 2, "line": line("Print", "0.5", "10"), "position": 1 });
    let added = owner.go("POST", &lines, second).await.is(201).clone();
    assert_eq!(added["version"], 3);
    assert_eq!(
        order(&added),
        [(json!(1), json!("Print")), (json!(2), json!("Design"))]
    );
    assert_eq!(added["lines"][0]["net"], "5.00");
    assert_eq!(added["totals"]["lines_net"], "105.00");
    assert_eq!(added["totals"]["vat_total"], "22.05");
    assert_eq!(added["totals"]["payable"], "127.05");
    let print = added["lines"][0]["id"].as_str().unwrap().to_string();
    let line_uri = format!("{lines}/{print}");
    let change = json!({ "version": 3, "line": line("Print", "3", "10") });
    let updated = owner
        .go("PUT", &line_uri, change.clone())
        .await
        .is(200)
        .clone();
    assert_eq!(updated["version"], 4);
    assert_eq!(updated["lines"][0]["quantity"], "3");
    assert_eq!(updated["totals"]["payable"], "157.30");
    owner
        .go("PUT", &line_uri, change)
        .await
        .fails(409, "stale_version");
    let moved = owner
        .go(
            "POST",
            &format!("{line_uri}/move"),
            json!({ "version": 4, "position": 2 }),
        )
        .await;
    let moved = moved.is(200).clone();
    assert_eq!(moved["version"], 5);
    assert_eq!(
        order(&moved),
        [(json!(1), json!("Design")), (json!(2), json!("Print"))]
    );
    assert_eq!(moved["totals"]["payable"], "157.30");
    let removed = owner
        .go("DELETE", &format!("{line_uri}?version=5"), NO)
        .await;
    let removed = removed.is(200).clone();
    assert_eq!(removed["version"], 6);
    assert_eq!(order(&removed), [(json!(1), json!("Design"))]);
    assert_eq!(removed["totals"]["payable"], "121.00");
    let header = json!({ "version": 6, "header": {
        "client_id": client_id, "locale": "en", "discount_basis_points": 1000,
    }});
    let changed = owner.go("PUT", &uri, header).await.is(200).clone();
    assert_eq!(changed["version"], 7);
    assert_eq!(changed["locale"], "en");
    assert_eq!(changed["totals"]["allowance_total"], "10.00");
    assert_eq!(changed["totals"]["payable"], "108.90");
    assert_eq!(owner.go("GET", &uri, NO).await.is(200), &changed);
    let listed = owner
        .go("GET", &format!("{DOCUMENTS}?kind=quote"), NO)
        .await;
    let listed = listed.is(200)["documents"][0].clone();
    assert_eq!(listed["payable"], "108.90");
    assert_eq!(listed["client_name"], "Acme");
    assert_eq!(listed["currency"], "EUR");
    let other = owner
        .go("GET", &format!("{DOCUMENTS}?kind=other"), NO)
        .await;
    other.fails(400, "invalid_kind");
    let stale = json!({ "version": 1, "position": 1 });
    let stale = owner.go("POST", &format!("{line_uri}/move"), stale).await;
    stale.fails(409, "stale_version");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e9_permissions_csrf_and_bad_ids_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let (uri, client_id) = setup(&owner).await;
    let lines = format!("{uri}/lines");
    let added = owner
        .go(
            "POST",
            &lines,
            json!({ "version": 1, "line": line("A", "1", "1") }),
        )
        .await;
    let line_id = added.is(201)["lines"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let line_uri = format!("{lines}/{line_id}");
    let reader = owner.join("readonly").await;
    let create = json!({ "kind": "invoice", "header": { "client_id": client_id } });
    let denied = reader.go("POST", DOCUMENTS, create.clone()).await;
    denied.fails(403, "permission_denied");
    let denied = reader
        .go(
            "POST",
            &lines,
            json!({ "version": 2, "line": line("B", "1", "1") }),
        )
        .await;
    denied.fails(403, "permission_denied");
    let page = reader.go("GET", DOCUMENTS, NO).await;
    assert_eq!(page.is(200)["documents"].as_array().unwrap().len(), 1);
    assert_eq!(reader.go("GET", &uri, NO).await.is(200)["version"], 2);
    let line_body = json!({ "version": 2, "line": line("A", "1", "1") });
    let header = json!({ "version": 2, "header": { "client_id": client_id } });
    let move_body = json!({ "version": 2, "position": 1 });
    for (method, path, body) in [
        ("POST", DOCUMENTS.to_string(), create),
        ("PUT", uri.clone(), header.clone()),
        ("POST", lines.clone(), line_body.clone()),
        ("PUT", line_uri.clone(), line_body.clone()),
        ("DELETE", format!("{line_uri}?version=2"), NO),
        ("POST", format!("{line_uri}/move"), move_body.clone()),
    ] {
        let bare = send(&app, method, &path, &owner.cookie, "", body).await;
        bare.fails(403, "csrf_failed");
    }
    let bad_line = format!("{lines}/not-a-uuid");
    let bad_doc = format!("{DOCUMENTS}/not-a-uuid");
    for (method, path, body) in [
        ("PUT", bad_line.clone(), line_body.clone()),
        ("DELETE", format!("{bad_line}?version=2"), NO),
        ("POST", format!("{bad_line}/move"), move_body),
        ("GET", bad_doc.clone(), NO),
        ("PUT", bad_doc.clone(), header),
        ("POST", format!("{bad_doc}/lines"), line_body.clone()),
    ] {
        let reply = owner.go(method, &path, body).await;
        reply.fails(400, "invalid_id");
    }
    let invalid = json!({ "version": 2, "line": {
        "description": "", "quantity": "1,5", "unit": "bucket", "unit_price": "abc",
        "vat": { "category": "S", "basis_points": 0 },
    }});
    let invalid = owner.go("POST", &lines, invalid).await;
    invalid.fails(422, "validation_failed");
    let fields = invalid.body["error"]["fields"].as_array().unwrap().len();
    assert_eq!(fields, 5, "{}", invalid.text);
    let garbage = owner.go("GET", &format!("{DOCUMENTS}?cursor=x"), NO).await;
    garbage.fails(400, "invalid_cursor");
    let missing = format!("{DOCUMENTS}/00000000-0000-0000-0000-000000000000");
    owner.go("GET", &missing, NO).await.fails(404, "not_found");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e7_tiered_lines_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "tia@x.test").await;
    let (uri, _) = setup(&owner).await;
    let lines = format!("{uri}/lines");
    let mut tiered = line("Bolts", "250", "1.00");
    tiered["tiers"] = json!([
        { "from_quantity": "100", "unit_price": "0.90" },
        { "from_quantity": "1000", "unit_price": "0.75" },
    ]);
    let added = owner
        .go("POST", &lines, json!({ "version": 1, "line": tiered }))
        .await;
    let body = added.is(201);
    let first = &body["lines"][0];
    assert_eq!(first["effective_unit_price"], "0.9");
    assert_eq!(first["net"], "225.00");
    let next = json!({ "from_quantity": "1000", "unit_price": "0.75" });
    assert_eq!(first["next_tier"], next);
    assert_eq!(first["kind"], "item");
    assert_eq!(first["optional"], false);
    assert_eq!(body["optional_lines_net"], "0.00");
    let mut invalid = line("Bolts", "1", "1");
    invalid["tiers"] = json!([
        { "from_quantity": "100", "unit_price": "0.90" },
        { "from_quantity": "100", "unit_price": "0.80" },
        { "from_quantity": "0", "unit_price": "1" },
        { "from_quantity": "x", "unit_price": "y" },
    ]);
    let refused = owner
        .go("POST", &lines, json!({ "version": 2, "line": invalid }))
        .await;
    refused.fails(422, "validation_failed");
    let fields = refused.body["error"]["fields"].as_array().unwrap();
    let found: Vec<(&str, &str)> = fields
        .iter()
        .map(|f| (f["field"].as_str().unwrap(), f["code"].as_str().unwrap()))
        .collect();
    let expected = [
        ("line.tiers[2].from_quantity", "invalid_quantity"),
        ("line.tiers[3].from_quantity", "invalid_quantity"),
        ("line.tiers[3].unit_price", "invalid_price"),
        ("line.tiers", "tiers_not_ascending"),
    ];
    assert_eq!(found, expected, "{}", refused.text);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_an_amount_past_the_maximum_is_a_validation_error_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "max@example.com").await;
    let (uri, _) = setup(&owner).await;
    let lines = format!("{uri}/lines");
    let huge = line("Fictional work", "1000000000", "100000000");
    let refused = owner
        .go("POST", &lines, json!({ "version": 1, "line": huge }))
        .await;
    refused.fails(422, "validation_failed");
    let fields = &refused.body["error"]["fields"];
    assert_eq!(fields.as_array().unwrap().len(), 1, "{}", refused.text);
    assert_eq!(fields[0]["field"], "lines");
    assert_eq!(fields[0]["code"], "amount_too_large");
    let kept = owner.go("GET", &uri, NO).await.is(200).clone();
    assert_eq!(kept["version"], 1);
    assert!(kept["lines"].as_array().unwrap().is_empty());
    test_db.drop_db().await.unwrap();
}
