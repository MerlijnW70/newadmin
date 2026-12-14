#![cfg(test)]

use std::net::SocketAddr;

use api::{AppState, build_router};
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

const PASSWORD: &str = "correct horse battery";
const TEST_KEY: &str = "dGVzdC1rZXktdGVzdC1rZXktdGVzdC1rZXktdGVzdCE=";
const REAUTH: &str = "/api/v1/account/reauth";
const PROFILE: &str = "/api/v1/organization/profile";
const AUTONOMY: &str = "/api/v1/ai/autonomy";
const MEMBERS: &str = "/api/v1/members";
const INVITATIONS: &str = "/api/v1/members/invitations";
const ACCEPT: &str = "/api/v1/invitations/accept";
const SWITCH: &str = "/api/v1/auth/switch-organization";
const TOTP: &str = "/api/v1/account/mfa/totp";
const CONFIRM: &str = "/api/v1/account/mfa/totp/confirm";
const DISABLE: &str = "/api/v1/account/mfa/totp/disable";
const RECOVERY: &str = "/api/v1/account/mfa/recovery-codes";
const NO: Value = Value::Null;

fn app(db: &Db) -> Router {
    let settings =
        Settings::from_lookup(&|name: &str| (name == "APP_DATA_KEY").then(|| TEST_KEY.into()))
            .unwrap();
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
    db: Db,
    session: String,
    csrf: String,
    user: String,
    org: Value,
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
    let peer: SocketAddr = "198.51.100.61:5000".parse().unwrap();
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
    fn signed_in_by(&self, reply: &Reply) -> Client {
        assert!(reply.status < 300, "{}", reply.body);
        Client {
            session: reply.cookie("session"),
            csrf: reply.cookie("csrf"),
            org: reply.body["active_organization_id"].clone(),
            ..self.clone()
        }
    }

    async fn register(app: &Router, db: &Db, email: &str, organization: &str) -> Client {
        let body = json!({ "email": email, "password": PASSWORD,
            "display_name": "Kim Fictional", "organization_name": organization });
        let reply = send(app, "POST", "/api/v1/auth/register", "", "", body).await;
        assert_eq!(reply.status, 201, "{}", reply.body);
        let user = reply.body["account"]["user"]["id"].as_str().unwrap().into();
        let blank = Client {
            app: app.clone(),
            db: db.clone(),
            session: String::new(),
            csrf: String::new(),
            user,
            org: Value::Null,
        };
        blank.signed_in_by(&reply)
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        send(&self.app, method, uri, &self.session, &self.csrf, body).await
    }

    async fn join(&self, email: &str, role: &str) -> Client {
        let invite = json!({ "email": email, "role": role });
        let invited = self.go("POST", INVITATIONS, invite).await;
        let token = invited.is(201)["token"].clone();
        let user = Client::register(&self.app, &self.db, email, "Elsewhere").await;
        user.go("POST", ACCEPT, json!({ "token": token }))
            .await
            .is(200);
        user.switch(&self.org).await
    }

    async fn switch(&self, org: &Value) -> Client {
        let reply = self
            .go("POST", SWITCH, json!({ "organization_id": org }))
            .await;
        self.signed_in_by(&reply)
    }

    async fn age(&self) {
        sqlx::query(
            "UPDATE sessions SET authenticated_at = now() - interval '11 minutes' \
             WHERE user_id = $1::uuid",
        )
        .bind(&self.user)
        .execute(self.db.pool())
        .await
        .unwrap();
    }

    async fn reauth(&self, body: Value) -> Reply {
        self.go("POST", REAUTH, body).await
    }
}

fn member_uri(client: &Client) -> String {
    format!("{MEMBERS}/{}", client.user)
}

fn policy(version: i32, days: i32) -> Value {
    json!({ "expected_version": version, "deadline_days": days, "tools": [] })
}

async fn tenant_writes(
    owner: &Client,
    round: i32,
    patched: &Client,
    removed: &Client,
) -> [Reply; 5] {
    let profile = json!({ "version": round + 1, "profile": {} });
    let invite = json!({ "email": format!("guest{round}@example.com"), "role": "member" });
    let role = if round == 0 { "bookkeeper" } else { "member" };
    [
        owner.go("PUT", PROFILE, profile).await,
        owner.go("PUT", AUTONOMY, policy(round, 3 + round)).await,
        owner.go("POST", INVITATIONS, invite).await,
        owner
            .go("PATCH", &member_uri(patched), json!({ "role": role }))
            .await,
        owner.go("DELETE", &member_uri(removed), NO).await,
    ]
}

#[tokio::test]
async fn r5_tenant_routes_need_a_recent_sign_in() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = app(db);
    let owner = Client::register(&app, db, "ann@example.com", "Fictional Works").await;
    let bob = owner.join("bob@example.com", "member").await;
    let dave = owner.join("dave@example.com", "member").await;
    let erin = owner.join("erin@example.com", "member").await;
    let [profile, autonomy, invite, patch, delete] = tenant_writes(&owner, 0, &bob, &dave).await;
    assert_eq!(profile.is(200)["version"], 2);
    assert_eq!(autonomy.is(200)["version"], 1);
    invite.is(201);
    assert_eq!(patch.is(200)["role"], "bookkeeper");
    delete.is(204);
    owner.age().await;
    for reply in tenant_writes(&owner, 1, &bob, &erin).await {
        reply.fails(403, "reauth_required");
    }
    assert_eq!(owner.go("GET", PROFILE, NO).await.is(200)["version"], 2);
    let listed = owner.go("GET", MEMBERS, NO).await;
    assert_eq!(listed.is(200)["members"].as_array().unwrap().len(), 3);
    owner.reauth(json!({ "password": PASSWORD })).await.is(204);
    let [profile, autonomy, invite, patch, delete] = tenant_writes(&owner, 1, &bob, &erin).await;
    assert_eq!(profile.is(200)["version"], 3);
    assert_eq!(autonomy.is(200)["deadline_days"], 4);
    invite.is(201);
    assert_eq!(patch.is(200)["role"], "member");
    delete.is(204);
    test.drop_db().await.unwrap();
}

fn code(secret: &[u8; 20]) -> String {
    format_code(totp(secret, current_step()))
}

async fn rewind(db: &Db) {
    sqlx::query("UPDATE user_totp SET last_step = NULL")
        .execute(db.pool())
        .await
        .unwrap();
}

async fn enable(client: &Client) -> [u8; 20] {
    let reply = client.go("POST", TOTP, NO).await;
    let text = reply.is(200)["secret_base32"].as_str().unwrap();
    let secret: [u8; 20] = base32_decode(text).unwrap().try_into().unwrap();
    let confirm = json!({ "code": code(&secret) });
    client.go("POST", CONFIRM, confirm).await.is(200);
    rewind(&client.db).await;
    secret
}

async fn regenerate(client: &Client, secret: &[u8; 20]) -> Reply {
    let reply = client
        .go("POST", RECOVERY, json!({ "code": code(secret) }))
        .await;
    rewind(&client.db).await;
    reply
}

async fn disable(client: &Client, secret: &[u8; 20]) -> Reply {
    let body = json!({ "current_password": PASSWORD, "code": code(secret) });
    let reply = client.go("POST", DISABLE, body).await;
    rewind(&client.db).await;
    reply
}

#[tokio::test]
async fn r5_mfa_routes_need_a_recent_sign_in() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = app(db);
    let ann = Client::register(&app, db, "ann@example.com", "Fictional Works").await;
    let secret = enable(&ann).await;
    let codes = regenerate(&ann, &secret).await;
    assert_eq!(codes.is(200)["codes"].as_array().unwrap().len(), 10);
    disable(&ann, &secret).await.is(204);
    let secret = enable(&ann).await;
    ann.age().await;
    regenerate(&ann, &secret)
        .await
        .fails(403, "reauth_required");
    disable(&ann, &secret).await.fails(403, "reauth_required");
    let status = ann.go("GET", "/api/v1/account/mfa", NO).await;
    assert_eq!(status.is(200)["enabled"], true);
    let only_password = ann.reauth(json!({ "password": PASSWORD })).await;
    only_password.fails(422, "validation_failed");
    let field = &only_password.body["error"]["fields"][0];
    assert_eq!(
        (&field["field"], &field["code"]),
        (&json!("code"), &json!("mfa_code_required"))
    );
    let body = json!({ "password": PASSWORD, "code": code(&secret) });
    ann.reauth(body).await.is(204);
    rewind(db).await;
    regenerate(&ann, &secret).await.is(200);
    disable(&ann, &secret).await.is(204);
    test.drop_db().await.unwrap();
}

fn iban() -> String {
    let bban = "ZZZZ0000000001";
    let digits: String = format!("{bban}NL00")
        .chars()
        .map(|c| c.to_digit(36).unwrap().to_string())
        .collect();
    let rest = digits
        .chars()
        .fold(0u32, |rest, d| (rest * 10 + d.to_digit(10).unwrap()) % 97);
    format!("NL{:02}{bban}", 98 - rest)
}

#[tokio::test]
async fn e1_a_stale_session_works_until_the_iban_changes() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = app(db);
    let ann = Client::register(&app, db, "ann@example.com", "Fictional Works").await;
    ann.age().await;
    let client = json!({ "kind": "company", "name": "Fictional Mill BV" });
    let client = ann.go("POST", "/api/v1/clients", client).await;
    let create = json!({ "kind": "invoice", "header": { "client_id": client.is(201)["id"] } });
    let created = ann.go("POST", "/api/v1/documents", create).await;
    let uri = format!(
        "/api/v1/documents/{}",
        created.is(201)["id"].as_str().unwrap()
    );
    assert_eq!(ann.go("GET", &uri, NO).await.is(200)["kind"], "invoice");
    ann.go("GET", "/api/v1/documents", NO).await.is(200);
    let change = json!({ "version": 1, "profile": { "iban": iban() } });
    ann.go("PUT", PROFILE, change.clone())
        .await
        .fails(403, "reauth_required");
    let wrong = ann.reauth(json!({ "password": "wrong password!" })).await;
    wrong.fails(422, "validation_failed");
    let field = &wrong.body["error"]["fields"][0];
    assert_eq!(field["code"], "current_password_invalid");
    ann.go("PUT", PROFILE, change.clone())
        .await
        .fails(403, "reauth_required");
    let done = ann
        .reauth(json!({ "password": PASSWORD, "code": null }))
        .await;
    assert_eq!((done.status, &done.body), (204, &Value::Null));
    assert_eq!(ann.go("PUT", PROFILE, change).await.is(200)["iban"], iban());
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e4_switching_organization_does_not_refresh() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = app(db);
    let ann = Client::register(&app, db, "ann@example.com", "Fictional Works").await;
    let bob = Client::register(&app, db, "bob@example.com", "Other Works").await;
    let invited = bob
        .go(
            "POST",
            INVITATIONS,
            json!({ "email": "ann@example.com", "role": "admin" }),
        )
        .await;
    let token = invited.is(201)["token"].clone();
    ann.go("POST", ACCEPT, json!({ "token": token }))
        .await
        .is(200);
    ann.age().await;
    let moved = ann.switch(&bob.org).await;
    assert_eq!(moved.org, bob.org);
    let profile = json!({ "version": 1, "profile": {} });
    moved
        .go("PUT", PROFILE, profile.clone())
        .await
        .fails(403, "reauth_required");
    let back = moved.switch(&ann.org).await;
    back.go("PUT", PROFILE, profile.clone())
        .await
        .fails(403, "reauth_required");
    back.reauth(json!({ "password": PASSWORD })).await.is(204);
    back.go("PUT", PROFILE, profile.clone()).await.is(200);
    let again = back.switch(&bob.org).await;
    again.go("PUT", PROFILE, profile).await.is(200);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_r6_checks_run_in_order() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = app(db);
    let ann = Client::register(&app, db, "ann@example.com", "Fictional Works").await;
    let bob = ann.join("bob@example.com", "member").await;
    let other = Client::register(&app, db, "carol@example.com", "Third Works").await;
    ann.go("DELETE", &member_uri(&bob), NO).await.is(204);
    for stale in [&ann, &bob, &other] {
        stale.age().await;
    }
    let body = json!({ "version": 1, "profile": {} });
    send(&app, "PUT", PROFILE, "", "", body.clone())
        .await
        .fails(401, "unauthorized");
    send(&app, "PUT", PROFILE, &ann.session, "", body.clone())
        .await
        .fails(403, "csrf_failed");
    bob.go("PUT", PROFILE, body.clone())
        .await
        .fails(403, "forbidden");
    let no_org = "UPDATE sessions SET active_organization_id = NULL WHERE user_id = $1::uuid";
    sqlx::query(no_org)
        .bind(&other.user)
        .execute(db.pool())
        .await
        .unwrap();
    other
        .go("PUT", PROFILE, body.clone())
        .await
        .fails(403, "no_active_organization");
    send(
        &app,
        "POST",
        REAUTH,
        "",
        "",
        json!({ "password": PASSWORD }),
    )
    .await
    .fails(401, "unauthorized");
    let bare = send(
        &app,
        "POST",
        REAUTH,
        &ann.session,
        "",
        json!({ "password": PASSWORD }),
    )
    .await;
    bare.fails(403, "csrf_failed");
    ann.go("PUT", PROFILE, body.clone())
        .await
        .fails(403, "reauth_required");
    let unauthenticated = send(
        &app,
        "POST",
        DISABLE,
        "",
        "",
        json!({ "current_password": PASSWORD, "code": "000000" }),
    )
    .await;
    unauthenticated.fails(401, "unauthorized");
    let bare = send(
        &app,
        "POST",
        RECOVERY,
        &ann.session,
        "",
        json!({ "code": "000000" }),
    )
    .await;
    bare.fails(403, "csrf_failed");
    ann.go("POST", RECOVERY, json!({ "code": "000000" }))
        .await
        .fails(403, "reauth_required");
    let events: i64 =
        sqlx::query_scalar("SELECT count(*) FROM auth_events WHERE kind = 'reauthenticated'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(events, 0);
    test.drop_db().await.unwrap();
}
