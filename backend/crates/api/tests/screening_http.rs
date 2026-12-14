#![cfg(test)]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use api::{AppState, BreachList, PasswordPolicy, build_router};
use auth::breach::sha1_hex;
use auth::mfa::current_step;
use auth::totp::{base32_decode, format_code, totp};
use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, header};
use config::{AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

const LEAKED: &str = "copper lantern 1987";
const ALSO_LEAKED: &str = "violet meadow 2001";
const CLEAN: &str = "tidal saffron engine";
const EMAIL: &str = "ann.vries@example.com";
const TEST_KEY: &str = "dGVzdC1rZXktdGVzdC1rZXktdGVzdC1rZXktdGVzdCE=";
const REGISTER: &str = "/api/v1/auth/register";
const LOGIN: &str = "/api/v1/auth/login";
const SESSION: &str = "/api/v1/auth/session";
const PASSWORD_PATH: &str = "/api/v1/account/password";
const NO: Value = Value::Null;

struct ListFile(PathBuf);

impl Drop for ListFile {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_file(&self.0) {
            eprintln!("cannot remove {}: {error}", self.0.display());
        }
    }
}

fn breach_list() -> (ListFile, Arc<BreachList>) {
    let mut hashes: Vec<String> = [LEAKED, ALSO_LEAKED]
        .iter()
        .map(|p| String::from_utf8(sha1_hex(p).to_vec()).unwrap())
        .collect();
    hashes.sort();
    let text: String = hashes.iter().map(|h| format!("{h}:12\r\n")).collect();
    let path = std::env::temp_dir().join(format!("screening-http-{}.txt", Uuid::new_v4()));
    std::fs::write(&path, text).unwrap();
    let list = BreachList::open(&path).unwrap();
    (ListFile(path), Arc::new(list))
}

fn state(db: &Db) -> AppState {
    let settings =
        Settings::from_lookup(&|name: &str| (name == "APP_DATA_KEY").then(|| TEST_KEY.into()))
            .unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    AppState::new(identity, settings, Some(db.clone()))
}

fn plain(db: &Db) -> Router {
    build_router(state(db))
}

fn listed(db: &Db, list: &Arc<BreachList>) -> Router {
    let policy = PasswordPolicy::new("Test App", Some(Arc::clone(list)));
    build_router(state(db).with_password_policy(policy))
}

struct Reply {
    status: u16,
    set_cookies: Vec<String>,
    body: Value,
}

#[derive(Clone, Default)]
struct Who {
    session: String,
    csrf: String,
}

impl Reply {
    fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let found = self.set_cookies.iter().find(|c| c.starts_with(&prefix));
        let value = found.unwrap().get(prefix.len()..).unwrap();
        value.split(';').next().unwrap().to_string()
    }

    fn who(&self) -> Who {
        Who {
            session: self.cookie("session"),
            csrf: self.body["csrf_token"].as_str().unwrap().to_string(),
        }
    }

    fn field_codes(&self) -> Vec<(String, String)> {
        assert_eq!(self.status, 422, "{}", self.body);
        assert_eq!(self.body["error"]["code"], "validation_failed");
        let fields = self.body["error"]["fields"].as_array().unwrap();
        fields
            .iter()
            .map(|f| {
                let name = f["field"].as_str().unwrap().to_string();
                (name, f["code"].as_str().unwrap().to_string())
            })
            .collect()
    }
}

fn password_code(code: &str) -> Vec<(String, String)> {
    vec![("password".into(), code.into())]
}

async fn send(app: &Router, method: &str, uri: &str, who: &Who, body: Value) -> Reply {
    let mut builder = Request::builder().method(method).uri(uri);
    if !who.session.is_empty() {
        builder = builder.header(header::COOKIE, format!("session={}", who.session));
    }
    if !who.csrf.is_empty() {
        builder = builder.header("x-csrf-token", who.csrf.clone());
    }
    let body = match body {
        Value::Null => Body::empty(),
        body => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        }
    };
    let mut request = builder.body(body).unwrap();
    let peer: SocketAddr = "198.51.100.70:5000".parse().unwrap();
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

async fn register(app: &Router, email: &str, password: &str) -> Reply {
    let body = json!({ "email": email, "password": password,
        "display_name": "Ann Fictional", "organization_name": "Harbor Works" });
    send(app, "POST", REGISTER, &Who::default(), body).await
}

async fn login(app: &Router, password: &str) -> Reply {
    let body = json!({ "email": EMAIL, "password": password });
    send(app, "POST", LOGIN, &Who::default(), body).await
}

async fn change(app: &Router, who: &Who, current: &str, new: &str) -> Reply {
    let body = json!({ "current_password": current, "new_password": new });
    send(app, "PUT", PASSWORD_PATH, who, body).await
}

async fn session_flag(app: &Router, who: &Who) -> Value {
    let reply = send(app, "GET", SESSION, who, NO).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.body["password_change_required"].clone()
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn breach_events(db: &Db) -> i64 {
    count(
        db,
        "SELECT count(*) FROM auth_events WHERE kind = 'password_breach_detected'",
    )
    .await
}

async fn compromised(db: &Db) -> bool {
    let sql = "SELECT password_compromised_at IS NOT NULL FROM users WHERE email = $1";
    sqlx::query_scalar(sql)
        .bind(EMAIL)
        .fetch_one(db.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn register_returns_422_with_each_screening_code() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let (_file, list) = breach_list();
    let app = listed(db, &list);
    let cases = [
        ("short pw", "password_length"),
        ("abcdefghijklmn", "password_pattern"),
        ("1111111111111", "password_pattern"),
        ("harbor works 2026", "password_context"),
        ("dear fictional one", "password_context"),
        ("ann.vries forever", "password_context"),
        ("my Test App secret", "password_context"),
        (LEAKED, "password_breached"),
        (ALSO_LEAKED, "password_breached"),
    ];
    for (password, code) in cases {
        let reply = register(&app, EMAIL, password).await;
        assert_eq!(reply.field_codes(), password_code(code), "{password}");
    }
    let reply = register(&app, "not-an-email", LEAKED).await;
    let expected = vec![
        ("email".to_string(), "invalid_email".to_string()),
        ("password".to_string(), "password_breached".to_string()),
    ];
    assert_eq!(reply.field_codes(), expected);
    let ok = register(&app, EMAIL, CLEAN).await;
    assert_eq!(ok.status, 201, "{}", ok.body);
    assert_eq!(ok.body["password_change_required"], json!(false));
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn the_default_policy_uses_the_identity_app_name() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = plain(db);
    let reply = register(&app, EMAIL, "my test app 2026").await;
    assert_eq!(reply.field_codes(), password_code("password_context"));
    let reply = register(&app, EMAIL, "zyxwvutsrqponm").await;
    assert_eq!(reply.field_codes(), password_code("password_pattern"));
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e1_a_breached_sign_up_creates_nothing() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let (_file, list) = breach_list();
    let app = listed(db, &list);
    let reply = register(&app, EMAIL, LEAKED).await;
    assert_eq!(reply.field_codes(), password_code("password_breached"));
    assert!(reply.set_cookies.is_empty(), "{:?}", reply.set_cookies);
    for table in ["users", "organizations", "memberships", "sessions"] {
        let total = count(db, &format!("SELECT count(*) FROM {table}")).await;
        assert_eq!(total, 0, "{table}");
    }
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn password_change_returns_422_with_each_screening_code() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let (_file, list) = breach_list();
    let app = listed(db, &list);
    let who = register(&app, EMAIL, CLEAN).await.who();
    let cases = [
        ("tiny", "password_length"),
        ("zyxwvutsrqpo", "password_pattern"),
        ("harbor works 2026", "password_context"),
        ("dear fictional one", "password_context"),
        ("vries and more!", "password_context"),
        ("test app forever", "password_context"),
        (LEAKED, "password_breached"),
    ];
    for (password, code) in cases {
        let reply = change(&app, &who, CLEAN, password).await;
        assert_eq!(reply.field_codes(), password_code(code), "{password}");
    }
    let reply = change(&app, &who, CLEAN, "fresh staple guitar").await;
    assert_eq!(reply.status, 204, "{}", reply.body);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_a_breached_login_signs_in_and_requires_a_change() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let (_file, list) = breach_list();
    let registered = register(&plain(db), EMAIL, LEAKED).await;
    assert_eq!(registered.status, 201, "{}", registered.body);
    assert_eq!(registered.body["password_change_required"], json!(false));
    let app = listed(db, &list);
    assert_eq!(login(&app, ALSO_LEAKED).await.status, 401);
    assert_eq!(breach_events(db).await, 0);
    assert!(!compromised(db).await);
    let first = login(&app, LEAKED).await;
    assert_eq!(first.status, 200, "{}", first.body);
    assert_eq!(first.body["password_change_required"], json!(true));
    let who = first.who();
    assert_eq!(session_flag(&app, &who).await, json!(true));
    assert_eq!(breach_events(db).await, 1);
    let second = login(&app, LEAKED).await;
    assert_eq!(second.status, 200, "{}", second.body);
    assert_eq!(second.body["password_change_required"], json!(true));
    assert_eq!(breach_events(db).await, 1);
    let event_user = count(
        db,
        "SELECT count(*) FROM auth_events e JOIN users u ON u.id = e.user_id \
         WHERE e.kind = 'password_breach_detected' AND e.ip = '198.51.100.70'::inet",
    )
    .await;
    assert_eq!(event_user, 1);
    let changed = change(&app, &who, LEAKED, CLEAN).await;
    assert_eq!(changed.status, 204, "{}", changed.body);
    assert_eq!(session_flag(&app, &who).await, json!(false));
    assert!(!compromised(db).await);
    let after = login(&app, CLEAN).await;
    assert_eq!(after.body["password_change_required"], json!(false));
    assert_eq!(breach_events(db).await, 1);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_the_mfa_challenge_path_also_marks_the_account() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let (_file, list) = breach_list();
    let plain = plain(db);
    let who = register(&plain, EMAIL, LEAKED).await.who();
    let start = send(&plain, "POST", "/api/v1/account/mfa/totp", &who, NO).await;
    assert_eq!(start.status, 200, "{}", start.body);
    let text = start.body["secret_base32"].as_str().unwrap();
    let secret: [u8; 20] = base32_decode(text).unwrap().try_into().unwrap();
    let code = format_code(totp(&secret, current_step()));
    let confirm = json!({ "code": code });
    let confirmed = send(
        &plain,
        "POST",
        "/api/v1/account/mfa/totp/confirm",
        &who,
        confirm,
    )
    .await;
    assert_eq!(confirmed.status, 200, "{}", confirmed.body);
    let app = listed(db, &list);
    let challenged = login(&app, LEAKED).await;
    assert_eq!(challenged.status, 202, "{}", challenged.body);
    assert!(compromised(db).await);
    assert_eq!(breach_events(db).await, 1);
    let challenge = challenged.body["challenge"].as_str().unwrap();
    let code = format_code(totp(&secret, current_step() + 1));
    let body = json!({ "challenge": challenge, "code": code });
    let done = send(
        &app,
        "POST",
        "/api/v1/auth/login/mfa",
        &Who::default(),
        body,
    )
    .await;
    assert_eq!(done.status, 200, "{}", done.body);
    assert_eq!(done.body["password_change_required"], json!(true));
    assert_eq!(breach_events(db).await, 1);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_without_a_list_listed_passwords_are_accepted_and_never_marked() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = plain(db);
    let registered = register(&app, EMAIL, LEAKED).await;
    assert_eq!(registered.status, 201, "{}", registered.body);
    let reply = login(&app, LEAKED).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.body["password_change_required"], json!(false));
    assert_eq!(session_flag(&app, &reply.who()).await, json!(false));
    let changed = change(&app, &reply.who(), LEAKED, ALSO_LEAKED).await;
    assert_eq!(changed.status, 204, "{}", changed.body);
    assert_eq!(breach_events(db).await, 0);
    assert!(!compromised(db).await);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e4_the_list_is_read_from_the_local_temp_file_only() {
    let (file, list) = breach_list();
    assert!(file.0.starts_with(std::env::temp_dir()));
    assert_eq!(list.path(), file.0.as_path());
    assert_eq!(list.size(), 2 * 45);
    assert_eq!(list.contains(LEAKED), Ok(true));
    assert_eq!(list.contains(CLEAN), Ok(false));
    let policy = PasswordPolicy::new("Test App", Some(list));
    let context = auth::PasswordContext::default();
    let error = policy.screen(ALSO_LEAKED, &context).await.unwrap().unwrap();
    assert_eq!(error.code, "password_breached");
    assert_eq!(policy.screen(CLEAN, &context).await, Ok(None));
}
