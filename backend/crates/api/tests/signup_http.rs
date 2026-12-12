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
use mail::{Mailbox, MemoryMailer, OutgoingMail};
use serde_json::{Value, json};
use tower::ServiceExt;

const TEST_KEY: &str = "dGVzdC1rZXktdGVzdC1rZXktdGVzdC1rZXktdGVzdCE=";
const REGISTER: &str = "/api/v1/auth/register";
const LOGIN: &str = "/api/v1/auth/login";
const SESSION: &str = "/api/v1/auth/session";
const VERIFY: &str = "/api/v1/auth/verify-email";
const SKIPPED: [&str; 2] = ["date", "x-request-id"];

fn router(db: &Db) -> Router {
    let mut settings =
        Settings::from_lookup(&|name: &str| (name == "APP_DATA_KEY").then(|| TEST_KEY.into()))
            .unwrap();
    let webauthn = WebauthnSettings::parse(TEST_ORIGIN, None, "Test App").unwrap();
    settings.webauthn = Some(webauthn);
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    build_router(AppState::new(identity, settings, Some(db.clone())))
}

#[derive(Debug, PartialEq, Eq)]
struct Raw {
    status: u16,
    headers: Vec<(String, Vec<u8>)>,
    body: Vec<u8>,
}

async fn raw(app: &Router, method: &str, uri: &str, cookie: &str, body: Value) -> Raw {
    let mut builder = Request::builder().method(method).uri(uri);
    if !cookie.is_empty() {
        builder = builder.header(header::COOKIE, cookie);
    }
    let request = if body.is_null() {
        builder.body(Body::empty()).unwrap()
    } else {
        let builder = builder.header(header::CONTENT_TYPE, "application/json");
        builder.body(Body::from(body.to_string())).unwrap()
    };
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let mut headers: Vec<(String, Vec<u8>)> = response
        .headers()
        .iter()
        .filter(|(name, _)| !SKIPPED.contains(&name.as_str()))
        .map(|(name, value)| (name.to_string(), value.as_bytes().to_vec()))
        .collect();
    headers.sort();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    Raw {
        status,
        headers,
        body: body.to_vec(),
    }
}

fn signup(email: &str, password: &str, organization: &str) -> Value {
    json!({
        "email": email,
        "password": password,
        "display_name": "Ann Fictional",
        "organization_name": organization,
    })
}

async fn deliver(db: &Db) -> Vec<OutgoingMail> {
    let mailer = MemoryMailer::new();
    let from = Mailbox::address("noreply@example.com");
    let key = DataKey::parse(TEST_KEY).unwrap();
    deliver_due(db, &key, &mailer, &from).await.unwrap();
    mailer.sent()
}

fn verify_token(mail: &OutgoingMail) -> String {
    let marker = format!("{TEST_ORIGIN}/verify-email#token=");
    let start = mail.text_body.find(&marker).unwrap() + marker.len();
    let rest = &mail.text_body[start..];
    rest.split_whitespace().next().unwrap().to_string()
}

fn session_cookie(reply: &Raw) -> String {
    let found = reply
        .headers
        .iter()
        .find(|(name, value)| name == "set-cookie" && value.starts_with(b"session="));
    let value = String::from_utf8(found.unwrap().1.clone()).unwrap();
    value.split(';').next().unwrap().to_string()
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

#[tokio::test]
async fn r4_e2_new_and_existing_addresses_get_byte_identical_answers() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = router(db);
    let first = Token::generate().encode();
    let body = signup("ann@example.com", &first, "Fictional Works");
    let new = raw(&app, "POST", REGISTER, "", body).await;
    let second = Token::generate().encode();
    let body = signup(" Ann@Example.com ", &second, "Other Works");
    let existing = raw(&app, "POST", REGISTER, "", body).await;
    assert_eq!(new, existing);
    assert_eq!(new.status, 202);
    assert!(new.body.is_empty());
    assert!(new.headers.iter().all(|(name, _)| name != "set-cookie"));
    assert!(
        new.headers
            .contains(&("content-length".into(), b"0".to_vec()))
    );
    assert_eq!(count(db, "SELECT count(*) FROM users").await, 1);
    assert_eq!(count(db, "SELECT count(*) FROM sessions").await, 0);
    let sql = "SELECT count(*) FROM account_mails WHERE kind = 'signup_existing'";
    assert_eq!(count(db, sql).await, 1);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r7_a_new_account_verifies_through_the_mail_link_and_then_signs_in() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = router(db);
    let password = Token::generate().encode();
    let body = signup("ann@example.com", &password, "Fictional Works");
    assert_eq!(raw(&app, "POST", REGISTER, "", body).await.status, 202);
    let sent = deliver(db).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].to, ["ann@example.com"]);
    let token = verify_token(&sent[0]);
    let verified = raw(&app, "POST", VERIFY, "", json!({ "token": token })).await;
    assert_eq!(verified.status, 204);
    let login = json!({ "email": "ann@example.com", "password": password });
    let signed_in = raw(&app, "POST", LOGIN, "", login).await;
    assert_eq!(signed_in.status, 200);
    let cookie = session_cookie(&signed_in);
    let session = raw(&app, "GET", SESSION, &cookie, Value::Null).await;
    assert_eq!(session.status, 200);
    let session: Value = serde_json::from_slice(&session.body).unwrap();
    assert_eq!(session["email_verified"], json!(true));
    assert_eq!(session["account"]["user"]["email"], "ann@example.com");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_a_pending_signup_still_revokes_the_callers_session() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = router(db);
    let password = Token::generate().encode();
    let body = signup("ann@example.com", &password, "Fictional Works");
    raw(&app, "POST", REGISTER, "", body).await;
    let token = verify_token(&deliver(db).await[0]);
    let verified = raw(&app, "POST", VERIFY, "", json!({ "token": token })).await;
    assert_eq!(verified.status, 204);
    let login = json!({ "email": "ann@example.com", "password": password });
    let cookie = session_cookie(&raw(&app, "POST", LOGIN, "", login).await);
    assert_eq!(
        raw(&app, "GET", SESSION, &cookie, Value::Null).await.status,
        200
    );
    let other = Token::generate().encode();
    let body = signup("bob@example.com", &other, "Bob Works");
    let reply = raw(&app, "POST", REGISTER, &cookie, body).await;
    assert_eq!(reply.status, 202);
    assert!(reply.headers.iter().all(|(name, _)| name != "set-cookie"));
    assert_eq!(
        raw(&app, "GET", SESSION, &cookie, Value::Null).await.status,
        401
    );
    test_db.drop_db().await.unwrap();
}
