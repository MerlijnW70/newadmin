#![cfg(test)]

use std::net::SocketAddr;

use api::{AppState, build_router};
use auth::deliver_due;
use auth::testing::{TEST_ORIGIN, TestPasskey};
use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, header};
use config::{AppIdentity, DataKey, Settings, WebauthnSettings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use mail_transport::{Mailbox, MemoryMailer};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";
const TEST_KEY: &str = "dGVzdC1rZXktdGVzdC1rZXktdGVzdC1rZXktdGVzdCE=";
const LOGIN_START: &str = "/api/v1/auth/passkey/start";
const LOGIN_FINISH: &str = "/api/v1/auth/passkey/finish";
const REGISTER_START: &str = "/api/v1/account/passkeys/register/start";
const REGISTER_FINISH: &str = "/api/v1/account/passkeys/register/finish";
const PASSKEYS: &str = "/api/v1/account/passkeys";
const REAUTH_START: &str = "/api/v1/account/reauth/passkey/start";
const REAUTH_FINISH: &str = "/api/v1/account/reauth/passkey/finish";
const NO: Value = Value::Null;

fn router(db: &Db, passkeys: bool) -> Router {
    let mut settings =
        Settings::from_lookup(&|name: &str| (name == "APP_DATA_KEY").then(|| TEST_KEY.into()))
            .unwrap();
    if passkeys {
        let webauthn = WebauthnSettings::parse(TEST_ORIGIN, None, "Test App").unwrap();
        settings.webauthn = Some(webauthn);
    }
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
}

impl Reply {
    fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let found = self.set_cookies.iter().find(|c| c.starts_with(&prefix));
        let rest = found.unwrap().get(prefix.len()..).unwrap();
        rest.split(';').next().unwrap().to_string()
    }

    fn is(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.body);
        &self.body
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.body);
        assert_eq!(self.body["error"]["code"], code, "{}", self.body);
    }
}

#[derive(Clone)]
struct Client {
    app: Router,
    session: String,
    csrf: String,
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
        builder = builder.header(header::COOKIE, format!("session={cookie}"));
    }
    if !csrf.is_empty() {
        builder = builder.header("x-csrf-token", csrf);
    }
    let body = if body.is_null() {
        Body::empty()
    } else {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(body.to_string())
    };
    let mut request = builder.body(body).unwrap();
    let peer: SocketAddr = "198.51.100.62:5000".parse().unwrap();
    request.extensions_mut().insert(ConnectInfo(peer));
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let set_cookies = response.headers().get_all(header::SET_COOKIE).iter();
    let set_cookies = set_cookies
        .map(|v| v.to_str().unwrap().to_string())
        .collect();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Reply {
        status,
        set_cookies,
        body,
    }
}

impl Client {
    fn from_reply(app: &Router, reply: &Reply) -> Client {
        assert!(reply.status < 300, "{}", reply.body);
        Client {
            app: app.clone(),
            session: reply.cookie("session"),
            csrf: reply.cookie("csrf"),
        }
    }

    async fn register(app: &Router, db: &Db, email: &str) -> Client {
        let body = json!({ "email": email, "password": PASSWORD,
            "display_name": "Kim Fictional", "organization_name": "Fictional Works" });
        let reply = send(app, "POST", "/api/v1/auth/register", "", "", body).await;
        assert_eq!(reply.status, 202, "{}", reply.body);
        let mailer = MemoryMailer::new();
        let from = Mailbox::address("noreply@example.com");
        let key = DataKey::parse(TEST_KEY).unwrap();
        deliver_due(db, &key, &mailer, &from).await.unwrap();
        let marker = format!("{TEST_ORIGIN}/verify-email#token=");
        let text = &mailer.sent()[0].text_body;
        let start = text.find(&marker).unwrap() + marker.len();
        let token = text
            .get(start..)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap();
        let verify = json!({ "token": token });
        let verified = send(app, "POST", "/api/v1/auth/verify-email", "", "", verify).await;
        assert_eq!(verified.status, 204, "{}", verified.body);
        let login = json!({ "email": email, "password": PASSWORD });
        let reply = send(app, "POST", "/api/v1/auth/login", "", "", login).await;
        Client::from_reply(app, &reply)
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        send(&self.app, method, uri, &self.session, &self.csrf, body).await
    }

    async fn enroll(&self, key: &mut TestPasskey, name: &str) -> Reply {
        let started = self.go("POST", REGISTER_START, NO).await;
        let started = started.is(200);
        let credential = key.register(&started["options"]).unwrap();
        let body = json!({ "ceremony": started["ceremony"], "credential": credential,
            "name": name });
        self.go("POST", REGISTER_FINISH, body).await
    }
}

async fn age(db: &Db) {
    sqlx::query("UPDATE sessions SET authenticated_at = now() - interval '11 minutes'")
        .execute(db.pool())
        .await
        .unwrap();
}

#[tokio::test]
async fn r7_the_full_passkey_flow_over_http() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = router(db, true);
    let kim = Client::register(&app, db, "kim@example.com").await;
    let mut key = TestPasskey::new().unwrap();
    let view = kim.enroll(&mut key, "Laptop").await;
    let view = view.is(201).clone();
    assert_eq!(view["name"], "Laptop");
    assert_eq!(view["last_used_at"], NO);
    let list = kim.go("GET", PASSKEYS, NO).await;
    assert_eq!(list.is(200)["items"], json!([view]));
    let uri = format!("{PASSKEYS}/{}", view["id"].as_str().unwrap());
    let renamed = kim.go("PATCH", &uri, json!({ "name": "Work" })).await;
    assert_eq!(renamed.is(200)["name"], "Work");
    let started = send(&app, "POST", LOGIN_START, "", "", NO).await;
    let started = started.is(200).clone();
    assert_eq!(started["options"]["publicKey"]["rpId"], "app.example.com");
    let credential = key.sign(&started["options"]).unwrap();
    let body = json!({ "ceremony": started["ceremony"], "credential": credential });
    let signed = send(&app, "POST", LOGIN_FINISH, "", "", body.clone()).await;
    let issued = signed.is(200);
    assert_eq!(issued["account"]["user"]["email"], "kim@example.com");
    assert!(issued["active_organization_id"].is_string());
    let phone = Client::from_reply(&app, &signed);
    assert_ne!(phone.session, kim.session);
    let replay = send(&app, "POST", LOGIN_FINISH, "", "", body).await;
    replay.fails(400, "ceremony_invalid");
    age(db).await;
    phone
        .go("DELETE", &uri, NO)
        .await
        .fails(403, "reauth_required");
    let started = phone.go("POST", REAUTH_START, NO).await;
    let started = started.is(200).clone();
    let credential = key.sign(&started["options"]).unwrap();
    let body = json!({ "ceremony": started["ceremony"], "credential": credential });
    phone.go("POST", REAUTH_FINISH, body).await.is(204);
    phone.go("DELETE", &uri, NO).await.is(204);
    let list = phone.go("GET", PASSKEYS, NO).await;
    assert_eq!(list.is(200)["items"], json!([]));
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r7_access_errors_conflicts_and_unavailability() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = router(db, true);
    let kim = Client::register(&app, db, "kim@example.com").await;
    send(&app, "POST", REGISTER_START, "", "", NO)
        .await
        .fails(401, "unauthorized");
    send(&app, "POST", REGISTER_START, &kim.session, "", NO)
        .await
        .fails(403, "csrf_failed");
    let unknown = format!("{PASSKEYS}/{}", Uuid::new_v4());
    kim.go("PATCH", &unknown, json!({ "name": "Mine" }))
        .await
        .fails(404, "not_found");
    let user: Uuid = sqlx::query_scalar("SELECT id FROM users")
        .fetch_one(db.pool())
        .await
        .unwrap();
    for n in 0..20 {
        sqlx::query(
            "INSERT INTO passkeys (user_id, credential_id, passkey, name) \
             VALUES ($1, $2, '{}', $3)",
        )
        .bind(user)
        .bind(Uuid::new_v4().as_bytes().as_slice())
        .bind(format!("Key {n}"))
        .execute(db.pool())
        .await
        .unwrap();
    }
    kim.go("POST", REGISTER_START, NO)
        .await
        .fails(409, "passkey_limit");
    age(db).await;
    kim.go("POST", REGISTER_START, NO)
        .await
        .fails(403, "reauth_required");
    let off = router(db, false);
    send(&off, "POST", LOGIN_START, "", "", NO)
        .await
        .fails(503, "passkeys_unavailable");
    let off_kim = Client { app: off, ..kim };
    off_kim
        .go("GET", PASSKEYS, NO)
        .await
        .fails(503, "passkeys_unavailable");
    test.drop_db().await.unwrap();
}
