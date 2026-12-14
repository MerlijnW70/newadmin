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

fn client(name: &str) -> Value {
    json!({
        "kind": "company",
        "name": name,
        "vat_number": "nl 1234.56.789.b01",
        "address": { "postal_code": "1234ab" },
    })
}

fn names(reply: &Reply) -> Vec<Value> {
    let clients = reply.is(200)["clients"].as_array().unwrap();
    clients.iter().map(|c| c["name"].clone()).collect()
}

#[tokio::test]
async fn e9_owner_manages_a_client_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let created = owner.go("POST", CLIENTS, client("Acme")).await;
    let body = created.is(201).clone();
    assert_eq!(body["version"], 1);
    assert_eq!(body["vat_number"], "NL123456789B01");
    assert_eq!(body["address"]["postal_code"], "1234 AB");
    assert_eq!(body["address"]["country_code"], "NL");
    assert_eq!(body["payment_term_days"], 30);
    assert_eq!(body["document_locale"], "nl");
    assert_eq!(body["archived_at"], NO);
    let uri = format!("{CLIENTS}/{}", body["id"].as_str().unwrap());
    assert_eq!(owner.go("GET", &uri, NO).await.is(200), &body);
    let change = json!({ "version": 1, "client": client("Acme BV") });
    let updated = owner.go("PUT", &uri, change.clone()).await;
    assert_eq!(updated.is(200)["version"], 2);
    assert_eq!(updated.body["name"], "Acme BV");
    owner
        .go("PUT", &uri, change)
        .await
        .fails(409, "stale_version");
    let archive = format!("{uri}/archive");
    let archived = owner.go("POST", &archive, json!({ "version": 2 })).await;
    assert_eq!(archived.is(200)["version"], 3);
    assert!(archived.body["archived_at"].is_string());
    let again = owner.go("POST", &archive, json!({ "version": 3 })).await;
    again.fails(409, "already_archived");
    let listed = owner
        .go("GET", &format!("{CLIENTS}?archived=true"), NO)
        .await;
    assert_eq!(names(&listed), [json!("Acme BV")]);
    let restore = format!("{uri}/restore");
    let restored = owner.go("POST", &restore, json!({ "version": 3 })).await;
    assert_eq!(restored.is(200)["version"], 4);
    assert_eq!(restored.body["archived_at"], NO);
    for name in ["beta", "Gamma"] {
        owner.go("POST", CLIENTS, client(name)).await.is(201);
    }
    let first = owner.go("GET", &format!("{CLIENTS}?limit=2"), NO).await;
    assert_eq!(names(&first), [json!("Acme BV"), json!("beta")]);
    let cursor = first.body["next_cursor"].as_str().unwrap();
    let next = format!("{CLIENTS}?limit=2&cursor={cursor}");
    let second = owner.go("GET", &next, NO).await;
    assert_eq!(names(&second), [json!("Gamma")]);
    assert_eq!(second.body["next_cursor"], NO);
    let found = owner.go("GET", &format!("{CLIENTS}?q=gam"), NO).await;
    assert_eq!(names(&found), [json!("Gamma")]);
    let garbage = owner.go("GET", &format!("{CLIENTS}?cursor=x"), NO).await;
    garbage.fails(400, "invalid_cursor");
    let missing = format!("{CLIENTS}/00000000-0000-0000-0000-000000000000");
    owner.go("GET", &missing, NO).await.fails(404, "not_found");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e10_permissions_csrf_and_bad_ids_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let created = owner.go("POST", CLIENTS, client("Acme")).await;
    let uri = format!("{CLIENTS}/{}", created.is(201)["id"].as_str().unwrap());
    let reader = owner.join("readonly").await;
    let denied = reader.go("POST", CLIENTS, client("Nope")).await;
    denied.fails(403, "permission_denied");
    assert_eq!(names(&reader.go("GET", CLIENTS, NO).await), [json!("Acme")]);
    assert_eq!(reader.go("GET", &uri, NO).await.is(200)["name"], "Acme");
    let change = json!({ "version": 1, "client": client("Nope") });
    let denied = reader.go("PUT", &uri, change.clone()).await;
    denied.fails(403, "permission_denied");
    let bare = send(&app, "POST", CLIENTS, &owner.cookie, "", client("X")).await;
    bare.fails(403, "csrf_failed");
    let bare = send(&app, "PUT", &uri, &owner.cookie, "", change).await;
    bare.fails(403, "csrf_failed");
    let version = json!({ "version": 1 });
    for action in ["archive", "restore"] {
        let path = format!("{uri}/{action}");
        let bare = send(&app, "POST", &path, &owner.cookie, "", version.clone()).await;
        bare.fails(403, "csrf_failed");
    }
    let bad = format!("{CLIENTS}/not-a-uuid");
    let update = json!({ "version": 1, "client": client("X") });
    for (method, uri, body) in [
        ("GET", bad.clone(), NO),
        ("PUT", bad.clone(), update),
        ("POST", format!("{bad}/archive"), version.clone()),
        ("POST", format!("{bad}/restore"), version.clone()),
    ] {
        let reply = owner.go(method, &uri, body).await;
        reply.fails(400, "invalid_id");
    }
    let invalid = owner
        .go("POST", CLIENTS, json!({ "kind": "x", "name": "" }))
        .await;
    invalid.fails(422, "validation_failed");
    let fields = invalid.body["error"]["fields"].as_array().unwrap().len();
    assert_eq!(fields, 2, "{}", invalid.text);
    test_db.drop_db().await.unwrap();
}
