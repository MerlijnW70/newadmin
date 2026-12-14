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
const MEMBERS: &str = "/api/v1/members";
const INVITATIONS: &str = "/api/v1/members/invitations";
const ACCEPT: &str = "/api/v1/invitations/accept";
const SWITCH: &str = "/api/v1/auth/switch-organization";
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

struct Client {
    app: Router,
    cookie: String,
    csrf: String,
    user: Value,
    org: Value,
}

impl Client {
    fn from_reply(app: &Router, reply: &Reply) -> Client {
        assert!(reply.status < 300, "{}", reply.text);
        Client {
            app: app.clone(),
            cookie: format!("session={}", reply.cookie("session")),
            csrf: reply.cookie("csrf"),
            user: reply.body["account"]["user"]["id"].clone(),
            org: reply.body["active_organization_id"].clone(),
        }
    }

    async fn register(app: &Router, email: &str, organization: &str) -> Client {
        let body = json!({
            "email": email,
            "password": PASSWORD,
            "display_name": email,
            "organization_name": organization,
        });
        let reply = send(app, "POST", "/api/v1/auth/register", "", "", body).await;
        Client::from_reply(app, &reply)
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        send(&self.app, method, uri, &self.cookie, &self.csrf, body).await
    }

    async fn invite(&self, email: &str, role: &str) -> Reply {
        let body = json!({ "email": email, "role": role });
        self.go("POST", INVITATIONS, body).await
    }

    async fn join(&self, role: &str) -> Client {
        let email = format!("{role}@x.test");
        let invited = self.invite(&email, role).await;
        let token = invited.is(201)["token"].clone();
        let user = Client::register(&self.app, &email, "Elsewhere").await;
        user.go("POST", ACCEPT, json!({ "token": token }))
            .await
            .is(200);
        let switch = json!({ "organization_id": self.org });
        let reply = user.go("POST", SWITCH, switch).await;
        Client::from_reply(&self.app, &reply)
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

fn emails(reply: &Reply) -> Vec<Value> {
    let members = reply.is(200)["members"].as_array().unwrap();
    members.iter().map(|m| m["email"].clone()).collect()
}

#[tokio::test]
async fn e9_invite_accept_switch_and_list_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = Client::register(&app, "ann@x.test", "Acme").await;
    let invited = owner.invite("Bob@X.test", "admin").await;
    let body = invited.is(201);
    assert_eq!(body["token"].as_str().unwrap().len(), 43);
    assert_eq!(body["invitation"]["email"], "bob@x.test");
    assert_eq!(body["invitation"]["role"], "admin");
    assert_eq!(body["invitation"]["invited_by"], owner.user);
    let token = body["token"].clone();
    let listed = owner.go("GET", INVITATIONS, NO).await;
    let pending = listed.is(200)["invitations"].clone();
    assert_eq!(pending, json!([body["invitation"]]));
    let bob = Client::register(&app, "bob@x.test", "Bob Co").await;
    let accepted = bob.go("POST", ACCEPT, json!({ "token": token })).await;
    let expected = json!({
        "organization_id": owner.org,
        "name": "Acme",
        "slug": "acme",
        "role": "admin",
    });
    assert_eq!(accepted.is(200), &expected);
    let session = bob.go("GET", "/api/v1/auth/session", NO).await;
    assert_eq!(session.is(200)["active_organization_id"], bob.org);
    let switch = json!({ "organization_id": owner.org });
    let switched = bob.go("POST", SWITCH, switch).await;
    let bob = Client::from_reply(&app, &switched);
    let listed = owner.go("GET", MEMBERS, NO).await;
    assert_eq!(emails(&listed), [json!("ann@x.test"), json!("bob@x.test")]);
    let roles = &listed.body["members"];
    assert_eq!(
        (&roles[0]["role"], &roles[1]["role"]),
        (&json!("owner"), &json!("admin"))
    );
    assert_eq!(roles[1]["user_id"], bob.user);
    assert_eq!(emails(&bob.go("GET", MEMBERS, NO).await).len(), 2);
    assert!(owner.go("GET", INVITATIONS, NO).await.is(200)["invitations"] == json!([]));
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e10_removed_users_are_locked_out_and_permissions_hold() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = Client::register(&app, "ann@x.test", "Acme").await;
    let member = owner.join("member").await;
    let uri = format!("{MEMBERS}/{}", member.user.as_str().unwrap());
    let changed = owner
        .go("PATCH", &uri, json!({ "role": "bookkeeper" }))
        .await;
    assert_eq!(changed.is(200)["role"], "bookkeeper");
    assert_eq!(changed.body["user_id"], member.user);
    member.go("GET", MEMBERS, NO).await.is(200);
    owner.go("DELETE", &uri, NO).await.is(204);
    member.go("GET", MEMBERS, NO).await.fails(403, "forbidden");
    let reader = owner.join("readonly").await;
    reader
        .invite("eve@x.test", "member")
        .await
        .fails(403, "permission_denied");
    let listed = reader.go("GET", INVITATIONS, NO).await;
    listed.fails(403, "permission_denied");
    let bare = send(&app, "POST", INVITATIONS, &owner.cookie, "", json!({})).await;
    bare.fails(403, "csrf_failed");
    let bare = send(&app, "DELETE", &uri, &owner.cookie, "", NO).await;
    bare.fails(403, "csrf_failed");
    let accept = json!({ "token": "x" });
    let bare = send(&app, "POST", ACCEPT, &owner.cookie, "", accept).await;
    bare.fails(403, "csrf_failed");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn revoking_and_bad_path_ids_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = Client::register(&app, "ann@x.test", "Acme").await;
    let invited = owner.invite("bob@x.test", "member").await;
    let id = invited.is(201)["invitation"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let token = invited.body["token"].clone();
    let uri = format!("{INVITATIONS}/{id}");
    owner.go("DELETE", &uri, NO).await.is(204);
    owner.go("DELETE", &uri, NO).await.fails(404, "not_found");
    let bob = Client::register(&app, "bob@x.test", "Bob Co").await;
    let reply = bob.go("POST", ACCEPT, json!({ "token": token })).await;
    reply.fails(404, "not_found");
    for (method, uri) in [
        ("DELETE", format!("{INVITATIONS}/not-a-uuid")),
        ("DELETE", format!("{MEMBERS}/not-a-uuid")),
        ("PATCH", format!("{MEMBERS}/not-a-uuid")),
    ] {
        let reply = owner.go(method, &uri, json!({ "role": "member" })).await;
        reply.fails(400, "invalid_id");
        let message = &reply.body["error"]["message"];
        assert_eq!(message, "The id in the path must be a UUID");
    }
    let me = format!("{MEMBERS}/{}", owner.user.as_str().unwrap());
    owner.go("DELETE", &me, NO).await.fails(409, "last_owner");
    let anonymous = send(&app, "POST", ACCEPT, "", "", json!({ "token": "x" })).await;
    anonymous.fails(401, "unauthorized");
    test_db.drop_db().await.unwrap();
}
