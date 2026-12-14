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
const NUMBERING: &str = "/api/v1/numbering";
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

async fn year(db: &Db) -> String {
    let sql = "SELECT to_char((now() AT TIME ZONE 'Europe/Amsterdam')::date, 'YYYY')";
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

#[tokio::test]
async fn e8_owner_reads_and_changes_numbering_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let year = year(test_db.db()).await;
    let owner = User::register(&app, "ann@x.test").await;
    let listed = owner.go("GET", NUMBERING, NO).await;
    let invoice = json!({
        "kind": "invoice",
        "template": "F-{YYYY}-{SEQ:4}",
        "reset": "yearly",
        "version": 0,
        "next_number": format!("F-{year}-0001"),
        "period": year,
    });
    let series = &listed.is(200)["series"];
    assert_eq!(series[0], invoice);
    assert_eq!(series[1]["next_number"], format!("O-{year}-0001"));
    assert_eq!(series.as_array().unwrap().len(), 3);
    let uri = format!("{NUMBERING}/invoice");
    let change = json!({ "version": 0, "template": "F{YY}-{SEQ:3}", "reset": "yearly" });
    let saved = owner.go("PUT", &uri, change.clone()).await;
    let short = year.get(2..).unwrap();
    let expected = json!({
        "kind": "invoice",
        "template": "F{YY}-{SEQ:3}",
        "reset": "yearly",
        "version": 1,
        "next_number": format!("F{short}-001"),
        "period": year,
    });
    assert_eq!(saved.is(200), &expected);
    owner
        .go("PUT", &uri, change)
        .await
        .fails(409, "stale_version");
    let next = owner
        .go("PUT", &format!("{uri}/next"), json!({ "next": 42 }))
        .await;
    assert_eq!(next.is(200)["next_number"], format!("F{short}-042"));
    let future = json!({ "period_date": "2099-01-01", "next": 7 });
    let next = owner.go("PUT", &format!("{uri}/next"), future).await;
    assert_eq!(next.is(200)["next_number"], format!("F{short}-042"));
    let lower = owner
        .go("PUT", &format!("{uri}/next"), json!({ "next": 41 }))
        .await;
    lower.fails(409, "would_reuse_number");
    let bad = json!({ "version": 1, "template": "F {YYYY}-{SEQ:4}", "reset": "yearly" });
    let bad = owner.go("PUT", &uri, bad).await;
    bad.fails(422, "validation_failed");
    assert_eq!(bad.body["error"]["fields"][0]["field"], "template");
    assert_eq!(bad.body["error"]["fields"][0]["code"], "invalid_template");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e8_permissions_csrf_and_bad_kinds_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let series = json!({ "version": 0, "template": "F-{YYYY}-{SEQ:4}", "reset": "yearly" });
    let next = json!({ "next": 5 });
    let invoice = format!("{NUMBERING}/invoice");
    let invoice_next = format!("{invoice}/next");
    for (uri, body) in [
        (format!("{NUMBERING}/foo"), series.clone()),
        (format!("{NUMBERING}/foo/next"), next.clone()),
    ] {
        owner.go("PUT", &uri, body).await.fails(400, "invalid_kind");
    }
    for (uri, body) in [(&invoice, &series), (&invoice_next, &next)] {
        let bare = send(&app, "PUT", uri, &owner.cookie, "", body.clone()).await;
        bare.fails(403, "csrf_failed");
    }
    let bookkeeper = owner.join("bookkeeper").await;
    let listed = bookkeeper.go("GET", NUMBERING, NO).await;
    assert_eq!(listed.is(200)["series"][1]["kind"], "quote");
    let member = owner.join("member").await;
    member.go("GET", NUMBERING, NO).await.is(200);
    for (uri, body) in [(&invoice, &series), (&invoice_next, &next)] {
        let denied = member.go("PUT", uri, body.clone()).await;
        denied.fails(403, "permission_denied");
    }
    let anonymous = send(&app, "GET", NUMBERING, "", "", NO).await;
    assert_eq!(anonymous.status, 401, "{}", anonymous.text);
    test_db.drop_db().await.unwrap();
}
