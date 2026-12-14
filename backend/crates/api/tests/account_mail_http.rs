#![cfg(test)]

use api::{AppState, build_router};
use auth::testing::TEST_ORIGIN;
use auth::{Token, deliver_due};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use config::{AppIdentity, DataKey, Settings, WebauthnSettings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use mail_transport::{Mailbox, MemoryMailer, OutgoingMail};
use serde_json::{Value, json};
use tower::ServiceExt;

const TEST_KEY: &str = "dGVzdC1rZXktdGVzdC1rZXktdGVzdC1rZXktdGVzdCE=";
const REGISTER: &str = "/api/v1/auth/register";
const LOGIN: &str = "/api/v1/auth/login";
const SESSION: &str = "/api/v1/auth/session";
const VERIFY: &str = "/api/v1/auth/verify-email";
const RESEND: &str = "/api/v1/account/verify-email/resend";
const RESET: &str = "/api/v1/auth/password-reset";
const CONFIRM: &str = "/api/v1/auth/password-reset/confirm";
const ANN: &str = "ann@example.com";
const NO: Value = Value::Null;

fn key() -> DataKey {
    DataKey::parse(TEST_KEY).unwrap()
}

fn router(db: &Db, mail: bool) -> Router {
    let mut settings =
        Settings::from_lookup(&|name: &str| (name == "APP_DATA_KEY").then(|| TEST_KEY.into()))
            .unwrap();
    if mail {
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
    text: String,
}

impl Reply {
    fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let found = self.set_cookies.iter().find(|c| c.starts_with(&prefix));
        let rest = found.unwrap().get(prefix.len()..).unwrap();
        rest.split(';').next().unwrap().to_string()
    }

    fn session(&self) -> String {
        format!("session={}", self.cookie("session"))
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.text);
        assert_eq!(self.body["error"]["code"], code, "{}", self.text);
    }
}

async fn go(app: &Router, uri: &str, cookie: &str, csrf: &str, body: Value) -> Reply {
    let method = if uri == SESSION { "GET" } else { "POST" };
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

fn signup_body(email: &str, password: &str) -> Value {
    json!({
        "email": email,
        "password": password,
        "display_name": "Ann Fictional",
        "organization_name": "Fictional Works",
    })
}

async fn register(app: &Router, password: &str) -> Reply {
    let reply = go(app, REGISTER, "", "", signup_body(ANN, password)).await;
    assert_eq!(reply.status, 201, "{}", reply.text);
    reply
}

async fn pending(app: &Router, password: &str) {
    let reply = go(app, REGISTER, "", "", signup_body(ANN, password)).await;
    assert_eq!((reply.status, reply.text.as_str()), (202, ""));
    assert!(reply.set_cookies.is_empty(), "{:?}", reply.set_cookies);
}

async fn sign_in(app: &Router, password: &str) -> Reply {
    let body = json!({ "email": ANN, "password": password });
    let reply = go(app, LOGIN, "", "", body).await;
    assert_eq!(reply.status, 200, "{}", reply.text);
    reply
}

async fn deliver(db: &Db) -> Vec<OutgoingMail> {
    let mailer = MemoryMailer::new();
    let from = Mailbox::address("noreply@example.com");
    deliver_due(db, &key(), &mailer, &from).await.unwrap();
    mailer.sent()
}

fn token_in(mail: &OutgoingMail, path: &str) -> String {
    let marker = format!("{TEST_ORIGIN}/{path}#token=");
    let start = mail.text_body.find(&marker).unwrap() + marker.len();
    let rest = mail.text_body.get(start..).unwrap();
    rest.split_whitespace().next().unwrap().to_string()
}

#[tokio::test]
async fn r3_signup_mail_verifies_the_address_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = router(db, true);
    let password = Token::generate().encode();
    pending(&app, &password).await;
    let sent = deliver(db).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].to, [ANN]);
    let token = token_in(&sent[0], "verify-email");
    let verified = go(&app, VERIFY, "", "", json!({ "token": token })).await;
    assert_eq!((verified.status, verified.text.as_str()), (204, ""));
    let signed_up = sign_in(&app, &password).await;
    let cookie = signed_up.session();
    let session = go(&app, SESSION, &cookie, "", NO).await;
    assert_eq!(session.body["email_verified"], json!(true));
    let again = go(&app, VERIFY, &cookie, "", json!({ "token": token })).await;
    again.fails(400, "token_invalid");
    let csrf = signed_up.cookie("csrf");
    let resend = go(&app, RESEND, &cookie, &csrf, NO).await;
    resend.fails(409, "email_already_verified");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_resend_queues_a_new_mail_and_is_throttled_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = router(db, true);
    let password = Token::generate().encode();
    pending(&app, &password).await;
    deliver(db).await;
    let signed_up = sign_in(&router(db, false), &password).await;
    deliver(db).await;
    let cookie = signed_up.session();
    let session = go(&app, SESSION, &cookie, "", NO).await;
    assert_eq!(session.body["email_verified"], json!(false));
    let csrf = signed_up.cookie("csrf");
    go(&app, RESEND, &cookie, "", NO)
        .await
        .fails(403, "csrf_failed");
    go(&app, RESEND, "", "", NO)
        .await
        .fails(401, "unauthorized");
    for _ in 0..3 {
        let resend = go(&app, RESEND, &cookie, &csrf, NO).await;
        assert_eq!((resend.status, resend.text.as_str()), (202, ""));
        assert_eq!(deliver(db).await.len(), 1);
    }
    go(&app, RESEND, &cookie, &csrf, NO)
        .await
        .fails(429, "rate_limited");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_password_reset_flows_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = router(db, true);
    let old = Token::generate().encode();
    pending(&app, &old).await;
    deliver(db).await;
    let signed_up = sign_in(&router(db, false), &old).await;
    deliver(db).await;
    for email in [ANN, "nobody@example.com"] {
        let reply = go(&app, RESET, "", "", json!({ "email": email })).await;
        assert_eq!((reply.status, reply.text.as_str()), (202, ""), "{email}");
    }
    let sent = deliver(db).await;
    assert_eq!(sent.len(), 1);
    let token = token_in(&sent[0], "reset-password");
    let weak = json!({ "token": token, "new_password": "short" });
    let refused = go(&app, CONFIRM, "", "", weak).await;
    refused.fails(422, "validation_failed");
    assert_eq!(
        refused.body["error"]["fields"][0]["code"],
        "password_length"
    );
    let new = Token::generate().encode();
    let body = json!({ "token": token, "new_password": new });
    let cookie = signed_up.session();
    let confirmed = go(&app, CONFIRM, &cookie, "", body.clone()).await;
    assert_eq!((confirmed.status, confirmed.text.as_str()), (204, ""));
    assert!(confirmed.set_cookies.is_empty());
    go(&app, SESSION, &cookie, "", NO)
        .await
        .fails(401, "unauthorized");
    go(&app, CONFIRM, "", "", body)
        .await
        .fails(400, "token_invalid");
    let notice = deliver(db).await;
    assert_eq!(notice[0].subject, "Je wachtwoord is gewijzigd");
    let stale = json!({ "email": ANN, "password": old });
    go(&app, LOGIN, "", "", stale)
        .await
        .fails(401, "unauthorized");
    let fresh = go(
        &app,
        LOGIN,
        "",
        "",
        json!({ "email": ANN, "password": new }),
    )
    .await;
    assert_eq!(fresh.status, 200, "{}", fresh.text);
    let session = go(&app, SESSION, &fresh.session(), "", NO).await;
    assert_eq!(session.body["email_verified"], json!(true));
    let alert = deliver(db).await;
    assert_eq!(alert[0].subject, "Nieuwe aanmelding op je account");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5b_without_a_public_origin_mail_flows_are_unavailable() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = router(db, false);
    let signed_up = register(&app, &Token::generate().encode()).await;
    assert!(deliver(db).await.is_empty());
    let cookie = signed_up.session();
    let csrf = signed_up.cookie("csrf");
    go(&app, RESEND, &cookie, &csrf, NO)
        .await
        .fails(503, "unavailable");
    let reply = go(&app, RESET, "", "", json!({ "email": ANN })).await;
    assert_eq!(reply.status, 202);
    assert!(deliver(db).await.is_empty());
    let token = Token::generate().encode();
    let body = json!({ "token": token, "new_password": Token::generate().encode() });
    go(&app, CONFIRM, "", "", body)
        .await
        .fails(503, "unavailable");
    let login = json!({ "email": ANN, "password": "x" });
    go(&app, LOGIN, "", "", login)
        .await
        .fails(401, "unauthorized");
    test_db.drop_db().await.unwrap();
}
