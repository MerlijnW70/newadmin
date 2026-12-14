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

const DRAFT: &str = "/api/v1/ai/draft-quote";
const PROPOSALS: &str = "/api/v1/ai/proposals";
const UNKNOWN: &str = "00000000-0000-0000-0000-000000000009";
const DEMO_NL: &str =
    "De AI draait in demomodus: er is geen API-sleutel ingesteld. Er is niets gewijzigd.";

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
    cookies: Vec<String>,
    body: Value,
}

impl Reply {
    fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let found = self.cookies.iter().find(|c| c.starts_with(&prefix));
        let rest = found.unwrap().get(prefix.len()..).unwrap();
        rest.split(';').next().unwrap().to_string()
    }

    fn is(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.body);
        &self.body
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.is(status)["error"]["code"], code, "{}", self.body);
    }
}

#[derive(Clone)]
struct User {
    app: Router,
    cookie: String,
    csrf: String,
    org: Value,
}

impl User {
    fn from_reply(app: &Router, reply: &Reply) -> User {
        assert!(reply.status < 300, "{}", reply.body);
        User {
            app: app.clone(),
            cookie: format!("session={}", reply.cookie("session")),
            csrf: reply.cookie("csrf"),
            org: reply.body["active_organization_id"].clone(),
        }
    }

    async fn register(app: &Router, email: &str) -> User {
        let body = json!({ "email": email, "password": "correct horse battery",
                           "display_name": email, "organization_name": email });
        let body = Some(("application/json", body.to_string().into_bytes()));
        let reply = send(app, "POST", "/api/v1/auth/register", ("", ""), body).await;
        User::from_reply(app, &reply)
    }

    fn signed_out(&self) -> User {
        User {
            cookie: String::new(),
            csrf: String::new(),
            ..self.clone()
        }
    }

    fn without_csrf(&self) -> User {
        User {
            csrf: String::new(),
            ..self.clone()
        }
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        let auth = (self.cookie.as_str(), self.csrf.as_str());
        let body = (!body.is_null()).then(|| ("application/json", body.to_string().into_bytes()));
        send(&self.app, method, uri, auth, body).await
    }

    async fn draft(&self, client: &str, request: &str) -> Reply {
        let body = json!({ "client_id": client, "request": request });
        self.go("POST", DRAFT, body).await
    }

    async fn check(&self, proposal: &str) -> Reply {
        let uri = format!("/api/v1/proposals/{proposal}/price-check");
        self.go("GET", &uri, Value::Null).await
    }

    async fn join(&self, role: &str) -> User {
        let email = format!("{role}@example.com");
        let invite = json!({ "email": email, "role": role });
        let invited = self.go("POST", "/api/v1/members/invitations", invite).await;
        let token = invited.is(201)["token"].clone();
        let user = User::register(&self.app, &email).await;
        let accept = json!({ "token": token });
        user.go("POST", "/api/v1/invitations/accept", accept)
            .await
            .is(200);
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
    (cookie, csrf): (&str, &str),
    body: Option<(&str, Vec<u8>)>,
) -> Reply {
    let mut builder = Request::builder().method(method).uri(uri);
    if !cookie.is_empty() {
        builder = builder.header(header::COOKIE, cookie);
    }
    if !csrf.is_empty() {
        builder = builder.header("x-csrf-token", csrf);
    }
    let request = match body {
        Some((content_type, bytes)) => builder
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(bytes)),
        None => builder.body(Body::empty()),
    };
    let response = app.clone().oneshot(request.unwrap()).await.unwrap();
    let status = response.status().as_u16();
    let cookies = response.headers().get_all(header::SET_COOKIE).iter();
    let cookies = cookies.map(|v| v.to_str().unwrap().to_string()).collect();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Reply {
        status,
        cookies,
        body,
    }
}

async fn scalar(db: &Db, sql: &str) -> String {
    let id: uuid::Uuid = sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap();
    id.to_string()
}

async fn client(db: &Db, org: &Value, name: &str, archived: bool) -> String {
    let archived_at = if archived { "now()" } else { "NULL" };
    let org = org.as_str().unwrap();
    let sql = format!(
        "INSERT INTO clients (organization_id, kind, name, archived_at) \
         VALUES ('{org}', 'company', '{name}', {archived_at}) RETURNING id"
    );
    scalar(db, &sql).await
}

async fn sent_quote(db: &Db, org: &Value, client: &str) {
    let org = org.as_str().unwrap();
    let sql = format!(
        "INSERT INTO documents (organization_id, kind, client_id, locale) \
         VALUES ('{org}', 'quote', '{client}', 'nl') RETURNING id"
    );
    let id = scalar(db, &sql).await;
    let line = format!(
        "INSERT INTO document_lines (organization_id, document_id, position, description, \
         quantity, unit, unit_price, vat_category, vat_basis_points) VALUES ('{org}', '{id}', 1, \
         'Advies op locatie', 1, 'hour', 85, 'S', 2100)"
    );
    sqlx::query(&line).execute(db.pool()).await.unwrap();
    let mut conn = db.pool().acquire().await.unwrap();
    let uuid = uuid::Uuid::parse_str(&id).unwrap();
    let frozen = documents::freeze(&mut conn, uuid).await.unwrap();
    let sent = format!(
        "UPDATE documents SET status = 'sent', number = 'O-2026-0001', \
         issue_date = DATE '2026-02-01', seller = '{{}}'::jsonb, buyer = '{{}}'::jsonb, \
         frozen_totals = $1 WHERE id = '{id}'"
    );
    let query = sqlx::query(&sent).bind(frozen);
    query.execute(&mut *conn).await.unwrap();
}

fn add(description: &str, price: &str) -> Value {
    json!({
        "tool": "documents.add_line",
        "input": {
            "id": { "$step": 0, "$pointer": "/id" },
            "expected_version": { "$step": 0, "$pointer": "/version" },
            "line": {
                "description": description, "quantity": "1", "unit": "hour",
                "unit_price": price, "vat": { "category": "S", "basis_points": 2100 },
                "kind": null, "optional": null, "tiers": null,
            },
            "position": null,
        },
    })
}

async fn proposal(user: &User, client: &str) -> String {
    let header = json!({ "client_id": client, "locale": null, "discount_basis_points": null,
                         "notes": null, "buyer_reference": null });
    let create =
        json!({ "tool": "documents.create", "input": { "kind": "quote", "header": header } });
    let steps = json!([
        create,
        add("Advies op locatie", "85.00"),
        add("Ontwerp", "0")
    ]);
    let body = json!({ "summary": "Draft quote", "steps": steps, "rationale": null });
    let reply = user.go("POST", PROPOSALS, body).await;
    reply.is(201)["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn r5_draft_quote_answers_200_401_403_404_and_422() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let owner = User::register(&app, "ann@example.com").await;
    let bakery = client(db, &owner.org, "Fictional Bakery BV", false).await;
    let archived = client(db, &owner.org, "Fictional Archive BV", true).await;
    owner
        .signed_out()
        .draft(&bakery, "Advice")
        .await
        .fails(401, "unauthorized");
    owner
        .without_csrf()
        .draft(&bakery, "Advice")
        .await
        .fails(403, "csrf_failed");
    for role in ["bookkeeper", "readonly"] {
        let member = owner.join(role).await;
        let reply = member.draft(&bakery, "Advice").await;
        reply.fails(403, "permission_denied");
    }
    owner.draft(UNKNOWN, "Advice").await.fails(404, "not_found");
    let refused = owner.draft(&archived, "Advice").await;
    refused.fails(422, "validation_failed");
    let fields = &refused.body["error"]["fields"];
    assert_eq!(fields[0]["field"], "client_id");
    assert_eq!(fields[0]["code"], "client_archived");
    let empty = owner.draft(&bakery, "   ").await;
    empty.fails(422, "validation_failed");
    assert_eq!(empty.body["error"]["fields"][0]["field"], "request");
    assert_eq!(empty.body["error"]["fields"][0]["code"], "invalid_length");
    let reply = owner.draft(&bakery, "Two hours of advice").await;
    let body = reply.is(200);
    assert_eq!(
        (body["mode"].as_str(), body["model"].as_str()),
        (Some("demo"), Some("demo"))
    );
    assert_eq!(body["reply"], DEMO_NL);
    assert_eq!(body["proposal"], Value::Null);
    assert_eq!(body["rounds"], 1);
    let member = owner.join("member").await;
    member.draft(&bakery, "Advice").await.is(200);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_price_check_answers_200_400_401_and_404() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let owner = User::register(&app, "ann@example.com").await;
    let bakery = client(db, &owner.org, "Fictional Bakery BV", false).await;
    sent_quote(db, &owner.org, &bakery).await;
    let id = proposal(&owner, &bakery).await;
    let readonly = owner.join("readonly").await;
    for user in [&owner, &readonly] {
        let reply = user.check(&id).await;
        let body = reply.is(200);
        assert_eq!(body["proposal_id"], json!(id));
        assert_eq!(body["lines"][0]["step"], 1);
        assert_eq!(body["lines"][0]["status"], "sourced");
        assert_eq!(body["lines"][0]["source"]["document_number"], "O-2026-0001");
        assert_eq!(body["lines"][0]["source"]["unit_price"], "85");
        assert_eq!(body["lines"][1]["status"], "missing");
        assert!(body["lines"][1].get("source").is_none());
        let totals = json!({ "lines": 2, "sourced": 1, "missing": 1, "unsourced": 0 });
        assert_eq!(body["totals"], totals);
    }
    owner
        .signed_out()
        .check(&id)
        .await
        .fails(401, "unauthorized");
    owner.without_csrf().check(&id).await.is(200);
    owner.check(UNKNOWN).await.fails(404, "not_found");
    owner.check("not-a-uuid").await.fails(400, "invalid_id");
    let stranger = User::register(&app, "rob@example.com").await;
    stranger.check(&id).await.fails(404, "not_found");
    test_db.drop_db().await.unwrap();
}
