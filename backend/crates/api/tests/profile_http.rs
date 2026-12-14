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
const PROFILE: &str = "/api/v1/organization/profile";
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

fn numeric(text: &str) -> String {
    let digit = |c: char| match c {
        '0'..='9' => c.to_string(),
        _ => (u32::from(c) - u32::from('A') + 10).to_string(),
    };
    text.chars().map(digit).collect()
}

fn mod97(digits: &str) -> u64 {
    let mut rest = String::new();
    for chunk in digits.as_bytes().chunks(7) {
        rest.push_str(std::str::from_utf8(chunk).unwrap());
        rest = (rest.parse::<u64>().unwrap() % 97).to_string();
    }
    rest.parse().unwrap()
}

fn iban(bban: &str) -> String {
    let check = 98 - mod97(&numeric(&format!("{bban}NL00")));
    format!("NL{check:02}{bban}")
}

fn bad_check(iban: &str) -> String {
    let check: u32 = iban.get(2..4).unwrap().parse().unwrap();
    format!("NL{:02}{}", (check + 1) % 100, iban.get(4..).unwrap())
}

fn field_codes(reply: &Reply) -> Vec<(String, String)> {
    let fields = reply.body["error"]["fields"].as_array().unwrap();
    let pair = |f: &Value| {
        let text = |key: &str| f[key].as_str().unwrap().to_string();
        (text("field"), text("code"))
    };
    fields.iter().map(pair).collect()
}

fn empty_profile(version: i32) -> Value {
    json!({
        "legal_name": null,
        "address": { "street": null, "postal_code": null, "city": null, "country_code": "NL" },
        "vat_number": null,
        "coc_number": null,
        "iban": null,
        "bic": null,
        "email": null,
        "phone": null,
        "website": null,
        "version": version,
        "missing_for_invoicing": [
            "legal_name", "address.street", "address.postal_code", "address.city",
            "vat_number", "coc_number", "iban",
        ],
    })
}

fn typed_profile(iban: &str) -> Value {
    json!({
        "legal_name": " Acme BV ",
        "address": { "street": "Main 1", "postal_code": "1234ab", "city": "Amsterdam" },
        "vat_number": "nl123456789b01",
        "coc_number": "1234 5678",
        "iban": iban,
        "bic": "zzzznl2a",
        "email": "Info@Example.NL",
        "phone": "020 123",
        "website": "https://example.test",
    })
}

fn stored_profile(iban: &str, version: i32) -> Value {
    json!({
        "legal_name": "Acme BV",
        "address": {
            "street": "Main 1", "postal_code": "1234 AB", "city": "Amsterdam", "country_code": "NL",
        },
        "vat_number": "NL123456789B01",
        "coc_number": "12345678",
        "iban": iban,
        "bic": "ZZZZNL2A",
        "email": "info@example.nl",
        "phone": "020 123",
        "website": "https://example.test",
        "version": version,
        "missing_for_invoicing": [],
    })
}

#[tokio::test]
async fn e7_owners_read_and_replace_the_profile_over_http() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let fresh = owner.go("GET", PROFILE, NO).await;
    assert_eq!(fresh.is(200), &empty_profile(1));
    let compact = iban("ZZZZ0000000001");
    let typed = format!(
        "{} {}",
        compact.get(..9).unwrap(),
        compact.get(9..).unwrap()
    )
    .to_lowercase();
    let body = json!({ "version": 1, "profile": typed_profile(&typed) });
    let bare = send(&app, "PUT", PROFILE, &owner.cookie, "", body.clone()).await;
    bare.fails(403, "csrf_failed");
    let saved = owner.go("PUT", PROFILE, body.clone()).await;
    assert_eq!(saved.is(200), &stored_profile(&compact, 2));
    let read = owner.go("GET", PROFILE, NO).await;
    assert_eq!(read.is(200), &stored_profile(&compact, 2));
    let stale = owner.go("PUT", PROFILE, body).await;
    stale.fails(409, "stale_version");
    let cleared = owner
        .go("PUT", PROFILE, json!({ "version": 2, "profile": {} }))
        .await;
    assert_eq!(cleared.is(200), &empty_profile(3));
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e5_one_put_reports_all_five_invalid_fields() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let profile = json!({
        "vat_number": "NL123",
        "iban": bad_check(&iban("ZZZZ0000000001")),
        "bic": "ABC",
        "website": "ftp://x",
        "coc_number": "123",
        "address": { "country_code": "NL" },
    });
    let reply = owner
        .go("PUT", PROFILE, json!({ "version": 1, "profile": profile }))
        .await;
    reply.fails(422, "validation_failed");
    let expected = [
        ("vat_number", "invalid_vat_number"),
        ("coc_number", "invalid_coc_number"),
        ("iban", "invalid_iban"),
        ("bic", "invalid_bic"),
        ("website", "invalid_url"),
    ];
    let expected: Vec<(String, String)> = expected
        .iter()
        .map(|(f, c)| (f.to_string(), c.to_string()))
        .collect();
    assert_eq!(field_codes(&reply), expected);
    let read = owner.go("GET", PROFILE, NO).await;
    assert_eq!(read.is(200), &empty_profile(1));
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e6_every_role_reads_only_managers_write_and_tenants_stay_apart() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let compact = iban("ZZZZ0000000001");
    let body = json!({ "version": 1, "profile": typed_profile(&compact) });
    let member = owner.join("member").await;
    let denied = member.go("PUT", PROFILE, body.clone()).await;
    denied.fails(403, "permission_denied");
    owner.go("PUT", PROFILE, body).await.is(200);
    let reader = owner.join("readonly").await;
    for user in [&member, &reader] {
        let read = user.go("GET", PROFILE, NO).await;
        assert_eq!(read.is(200), &stored_profile(&compact, 2));
    }
    let stranger = User::register(&app, "bob@x.test").await;
    let own = stranger.go("GET", PROFILE, NO).await;
    assert_eq!(own.is(200), &empty_profile(1));
    let anonymous = send(&app, "GET", PROFILE, "", "", NO).await;
    anonymous.fails(401, "unauthorized");
    test_db.drop_db().await.unwrap();
}
