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
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";
const DELIVERIES: &str = "/api/v1/outbox/deliveries";
const NAMESPACE: &str = "urn:iso:std:iso:20022:tech:xsd:camt.053.001.02";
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
    body: Value,
}

impl Reply {
    fn is(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.body);
        &self.body
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.body);
        assert_eq!(self.body["error"]["code"], code, "{}", self.body);
    }
}

struct Client {
    app: Router,
    db: Db,
    session: String,
    csrf: String,
    user: String,
    org: String,
}

fn cookie(response: &axum::http::Response<Body>, name: &str) -> String {
    let prefix = format!("{name}=");
    let found = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap())
        .find(|value| value.starts_with(&prefix))
        .unwrap();
    found
        .get(prefix.len()..)
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

async fn reply(response: axum::http::Response<Body>) -> Reply {
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Reply { status, body }
}

impl Client {
    async fn register(app: &Router, db: &Db, email: &str) -> Client {
        let body = json!({ "email": email, "password": PASSWORD,
            "display_name": "Kim Fictional", "organization_name": "Fictional Works" });
        let request = Request::post("/api/v1/auth/register")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let (session, csrf) = (cookie(&response, "session"), cookie(&response, "csrf"));
        let body = reply(response).await.is(201).clone();
        Client {
            app: app.clone(),
            db: db.clone(),
            session,
            csrf,
            user: body["account"]["user"]["id"].as_str().unwrap().into(),
            org: body["active_organization_id"].as_str().unwrap().into(),
        }
    }

    async fn send(&self, method: &str, uri: &str, kind: &str, body: Vec<u8>) -> Reply {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::COOKIE, format!("session={}", self.session))
            .header("x-csrf-token", &self.csrf);
        if !body.is_empty() {
            builder = builder.header(header::CONTENT_TYPE, kind);
        }
        let request = builder.body(Body::from(body)).unwrap();
        reply(self.app.clone().oneshot(request).await.unwrap()).await
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        let bytes = if body.is_null() {
            Vec::new()
        } else {
            body.to_string().into_bytes()
        };
        self.send(method, uri, "application/json", bytes).await
    }

    async fn sql(&self, sql: &str) {
        sqlx::query(sql)
            .bind(&self.user)
            .execute(self.db.pool())
            .await
            .unwrap();
    }

    async fn role(&self, role: &str) {
        let sql = format!("UPDATE memberships SET role = '{role}' WHERE user_id = $1::uuid");
        self.sql(&sql).await;
    }

    async fn age(&self) {
        let sql = "UPDATE sessions SET authenticated_at = now() - interval '11 minutes' \
                   WHERE user_id = $1::uuid";
        self.sql(sql).await;
    }

    async fn dead(&self, handler: &str) -> String {
        let sql = "WITH e AS (INSERT INTO outbox_events (tenant_id, topic, payload, routed_at) \
                   VALUES ($1::uuid, 'document.issued', '{}', now()) RETURNING id) \
                   INSERT INTO outbox_deliveries (event_id, handler, status, attempts, \
                   available_at, last_error) SELECT id, $2, 'dead', 8, now(), 'gave up' FROM e \
                   RETURNING event_id::text";
        sqlx::query_scalar(sql)
            .bind(&self.org)
            .bind(handler)
            .fetch_one(self.db.pool())
            .await
            .unwrap()
    }

    async fn events(&self) -> Vec<(String, Value)> {
        let sql = "SELECT topic, payload FROM outbox_events WHERE tenant_id = $1::uuid \
                   ORDER BY seq";
        sqlx::query_as(sql)
            .bind(&self.org)
            .fetch_all(self.db.pool())
            .await
            .unwrap()
    }
}

fn retry_uri(event: &str, handler: &str) -> String {
    format!("{DELIVERIES}/{event}/{handler}/retry")
}

#[tokio::test]
async fn r6_routes_list_and_retry_deliveries() {
    let test_db = TestDb::create().await.unwrap();
    let ann = Client::register(&app(test_db.db()), test_db.db(), "ann@example.com").await;
    let event = ann.dead("mail").await;
    let listed = ann
        .go("GET", &format!("{DELIVERIES}?status=dead&limit=5"), NO)
        .await;
    let deliveries = listed.is(200)["deliveries"].as_array().unwrap().clone();
    assert_eq!(deliveries.len(), 1);
    let entry = &deliveries[0];
    assert_eq!(
        (&entry["event_id"], &entry["handler"]),
        (&json!(event), &json!("mail"))
    );
    assert_eq!(
        (&entry["status"], &entry["attempts"]),
        (&json!("dead"), &json!(8))
    );
    assert_eq!(entry["last_error"], "gave up");
    assert_eq!(entry["topic"], "document.issued");
    let retried = ann.go("POST", &retry_uri(&event, "mail"), NO).await;
    let retried = retried.is(200);
    assert_eq!(
        (&retried["status"], &retried["attempts"]),
        (&json!("pending"), &json!(0))
    );
    assert_eq!(retried["last_error"], NO);
    ann.go("POST", &retry_uri(&event, "mail"), NO)
        .await
        .fails(409, "delivery_not_dead");
    let pending = ann
        .go("GET", &format!("{DELIVERIES}?status=pending"), NO)
        .await;
    assert_eq!(pending.is(200)["deliveries"][0]["event_id"], json!(event));
    let none = ann
        .go("GET", &format!("{DELIVERIES}?status=dead"), NO)
        .await;
    assert_eq!(none.is(200), &json!({ "deliveries": [] }));
    ann.go("GET", &format!("{DELIVERIES}?status=lost"), NO)
        .await
        .fails(400, "invalid_status");
    ann.go("POST", &retry_uri("not-a-uuid", "mail"), NO)
        .await
        .fails(400, "invalid_id");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r6_routes_need_org_manage_and_a_fresh_session_to_retry() {
    let test_db = TestDb::create().await.unwrap();
    let ann = Client::register(&app(test_db.db()), test_db.db(), "ann@example.com").await;
    let event = ann.dead("mail").await;
    ann.role("member").await;
    ann.go("GET", DELIVERIES, NO)
        .await
        .fails(403, "permission_denied");
    ann.go("POST", &retry_uri(&event, "mail"), NO)
        .await
        .fails(403, "permission_denied");
    ann.role("owner").await;
    ann.age().await;
    ann.go("GET", DELIVERIES, NO).await.is(200);
    ann.go("POST", &retry_uri(&event, "mail"), NO)
        .await
        .fails(403, "reauth_required");
    let status: String = sqlx::query_scalar("SELECT status FROM outbox_deliveries")
        .fetch_one(test_db.db().pool())
        .await
        .unwrap();
    assert_eq!(status, "dead");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r6_another_tenants_delivery_is_not_found() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let ann = Client::register(&app, test_db.db(), "ann@example.com").await;
    let bob = Client::register(&app, test_db.db(), "bob@example.com").await;
    let event = ann.dead("mail").await;
    bob.go("POST", &retry_uri(&event, "mail"), NO)
        .await
        .fails(404, "not_found");
    let listed = bob.go("GET", DELIVERIES, NO).await;
    assert_eq!(listed.is(200), &json!({ "deliveries": [] }));
    let unknown = Uuid::from_u128(7).to_string();
    ann.go("POST", &retry_uri(&unknown, "mail"), NO)
        .await
        .fails(404, "not_found");
    test_db.drop_db().await.unwrap();
}

fn camt(id: &str) -> Vec<u8> {
    let entry = |amount: &str| {
        format!(
            "<Ntry><Amt Ccy=\"EUR\">{amount}</Amt><CdtDbtInd>CRDT</CdtDbtInd>\
             <BookgDt><Dt>2026-01-15</Dt></BookgDt><AcctSvcrRef>BANKREF-1</AcctSvcrRef>\
             <NtryDtls><TxDtls><RmtInf><Ustrd>Fictional payment</Ustrd></RmtInf></TxDtls>\
             </NtryDtls></Ntry>"
        )
    };
    let entries = format!("{}{}", entry("10.00"), entry("20.00"));
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Document xmlns=\"{NAMESPACE}\">\
         <BkToCstmrStmt><Stmt><Id>{id}</Id><Acct><Id><IBAN>BE68539007547034</IBAN></Id></Acct>\
         {entries}</Stmt></BkToCstmrStmt></Document>"
    )
    .into_bytes()
}

#[tokio::test]
async fn r3_bank_imports_and_proposals_emit_their_events() {
    let test_db = TestDb::create().await.unwrap();
    let ann = Client::register(&app(test_db.db()), test_db.db(), "ann@example.com").await;
    let imported = ann
        .send(
            "POST",
            "/api/v1/bank/statements",
            "application/xml",
            camt("STMT-1"),
        )
        .await;
    let statement = imported.is(201)["statements"][0]["id"].clone();
    let client = |name: &str| {
        json!({ "tool": "clients.create",
            "input": { "input": { "kind": "company", "name": name } } })
    };
    let header = json!({ "client_id": { "$step": 0, "$pointer": "/id" } });
    let draft = json!({ "tool": "documents.create",
        "input": { "kind": "invoice", "header": header } });
    let body = json!({ "summary": "Draft for a fictional mill", "steps": [client("Fictional Mill"), draft, client("Fictional Bakery")] });
    let proposal = ann.go("POST", "/api/v1/ai/proposals", body).await;
    let proposal = proposal.is(201)["id"].clone();
    let expected = vec![
        (
            "bank.statement_imported".to_string(),
            json!({ "statement_id": statement, "transaction_count": 2 }),
        ),
        (
            "proposal.created".to_string(),
            json!({ "proposal_id": proposal, "tools": ["clients.create", "documents.create"] }),
        ),
    ];
    assert_eq!(ann.events().await, expected);
    test_db.drop_db().await.unwrap();
}
