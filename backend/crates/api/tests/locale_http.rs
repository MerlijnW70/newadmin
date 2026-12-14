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
const ACCOUNT_LOCALE: &str = "/api/v1/account/locale";
const DEFAULT_LOCALE: &str = "/api/v1/organization/default-locale";
const SESSION: &str = "/api/v1/auth/session";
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

fn locale(code: &str) -> Value {
    json!({ "locale": code })
}

fn field_codes(reply: &Reply) -> Vec<(String, String)> {
    let fields = reply.body["error"]["fields"].as_array().unwrap();
    let pair = |f: &Value| {
        (
            f["field"].as_str().unwrap().into(),
            f["code"].as_str().unwrap().into(),
        )
    };
    fields.iter().map(pair).collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(f, c)| (f.to_string(), c.to_string()))
        .collect()
}

#[tokio::test]
async fn e6_account_locale_is_set_over_http_and_shown_in_the_session() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let session = owner.go("GET", SESSION, NO).await;
    assert_eq!(session.is(200)["account"]["user"]["locale"], "nl");
    let set = owner.go("PUT", ACCOUNT_LOCALE, locale("en")).await;
    assert_eq!(set.is(200), &locale("en"));
    let session = owner.go("GET", SESSION, NO).await;
    let account = &session.is(200)["account"];
    assert_eq!(account["user"]["locale"], "en");
    assert_eq!(account["organizations"][0]["default_locale"], "nl");
    let bad = owner.go("PUT", ACCOUNT_LOCALE, locale("xx")).await;
    bad.fails(422, "validation_failed");
    assert_eq!(field_codes(&bad), pairs(&[("locale", "invalid_locale")]));
    let bare = send(&app, "PUT", ACCOUNT_LOCALE, &owner.cookie, "", locale("nl")).await;
    bare.fails(403, "csrf_failed");
    let reader = owner.join("readonly").await;
    let own = reader.go("PUT", ACCOUNT_LOCALE, locale("en")).await;
    assert_eq!(own.is(200), &locale("en"));
    let back = owner.go("PUT", ACCOUNT_LOCALE, locale("nl")).await;
    assert_eq!(back.is(200), &locale("nl"));
    let session = reader.go("GET", SESSION, NO).await;
    assert_eq!(session.is(200)["account"]["user"]["locale"], "en");
    let session = owner.go("GET", SESSION, NO).await;
    assert_eq!(session.is(200)["account"]["user"]["locale"], "nl");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e6_only_managers_set_the_organization_default_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let before = owner
        .go(
            "POST",
            CLIENTS,
            json!({ "kind": "company", "name": "Before" }),
        )
        .await;
    assert_eq!(before.is(201)["document_locale"], "nl");
    let member = owner.join("member").await;
    let denied = member.go("PUT", DEFAULT_LOCALE, locale("en")).await;
    denied.fails(403, "permission_denied");
    let bare = send(&app, "PUT", DEFAULT_LOCALE, &owner.cookie, "", locale("en")).await;
    bare.fails(403, "csrf_failed");
    let admin = owner.join("admin").await;
    let set = admin.go("PUT", DEFAULT_LOCALE, locale("en")).await;
    assert_eq!(set.is(200), &json!({ "default_locale": "en" }));
    let bad = admin.go("PUT", DEFAULT_LOCALE, locale("EN")).await;
    bad.fails(422, "validation_failed");
    assert_eq!(field_codes(&bad), pairs(&[("locale", "invalid_locale")]));
    let session = member.go("GET", SESSION, NO).await;
    let organizations = session.is(200)["account"]["organizations"]
        .as_array()
        .unwrap();
    let joined = |o: &&Value| o["id"] == owner.org;
    let (theirs, own): (Vec<&Value>, Vec<&Value>) = organizations.iter().partition(joined);
    assert_eq!((theirs.len(), own.len()), (1, 1));
    assert_eq!(theirs[0]["default_locale"], "en");
    assert_eq!(own[0]["default_locale"], "nl");
    assert_eq!(session.body["account"]["user"]["locale"], "nl");
    let uri = format!("{CLIENTS}/{}", before.body["id"].as_str().unwrap());
    assert_eq!(
        owner.go("GET", &uri, NO).await.is(200)["document_locale"],
        "nl"
    );
    let after = owner
        .go(
            "POST",
            CLIENTS,
            json!({ "kind": "person", "name": "After" }),
        )
        .await;
    assert_eq!(after.is(201)["document_locale"], "en");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e5_client_document_locale_is_validated_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let english = json!({ "kind": "company", "name": "Acme", "document_locale": "en" });
    let created = owner.go("POST", CLIENTS, english).await;
    assert_eq!(created.is(201)["document_locale"], "en");
    let french = json!({ "kind": "company", "name": "", "document_locale": "fr" });
    let refused = owner.go("POST", CLIENTS, french).await;
    refused.fails(422, "validation_failed");
    let expected = [
        ("name", "invalid_length"),
        ("document_locale", "invalid_locale"),
    ];
    assert_eq!(field_codes(&refused), pairs(&expected));
    let uri = format!("{CLIENTS}/{}", created.body["id"].as_str().unwrap());
    let change = json!({ "version": 1, "client": { "kind": "company", "name": "Acme" } });
    let updated = owner.go("PUT", &uri, change).await;
    assert_eq!(updated.is(200)["document_locale"], "nl");
    test_db.drop_db().await.unwrap();
}
