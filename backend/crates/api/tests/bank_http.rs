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

const STATEMENTS: &str = "/api/v1/bank/statements";
const TRANSACTIONS: &str = "/api/v1/bank/transactions";
const XML: &str = "application/xml";
const JSON: &str = "application/json";
const REGISTER: &str = "/api/v1/auth/register";
const LIMIT: usize = 10 * 1024 * 1024;
const NAMESPACE: &str = "urn:iso:std:iso:20022:tech:xsd:camt.053.001.02";
const UNKNOWN: &str = "00000000-0000-0000-0000-000000000009";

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
    text: String,
}

impl Reply {
    fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let found = self.cookies.iter().find(|c| c.starts_with(&prefix));
        let rest = found.unwrap().get(prefix.len()..).unwrap();
        rest.split(';').next().unwrap().to_string()
    }

    fn is(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.text);
        &self.body
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.is(status)["error"]["code"], code, "{}", self.text);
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
        let body = json!({ "email": email, "password": "correct horse battery",
                           "display_name": email, "organization_name": email });
        let bytes = body.to_string().into_bytes();
        let reply = send(app, "POST", REGISTER, ("", ""), Some((JSON, bytes))).await;
        User::from_reply(app, &reply)
    }

    fn signed_out(&self) -> User {
        User {
            app: self.app.clone(),
            cookie: String::new(),
            csrf: String::new(),
            org: self.org.clone(),
        }
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        let auth = (self.cookie.as_str(), self.csrf.as_str());
        let body = (!body.is_null()).then(|| (JSON, body.to_string().into_bytes()));
        send(&self.app, method, uri, auth, body).await
    }

    async fn upload(&self, content_type: &str, bytes: Vec<u8>) -> Reply {
        let auth = (self.cookie.as_str(), self.csrf.as_str());
        send(
            &self.app,
            "POST",
            STATEMENTS,
            auth,
            Some((content_type, bytes)),
        )
        .await
    }

    async fn join(&self, role: &str) -> User {
        let email = format!("{role}@x.test");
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
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    Reply {
        status,
        cookies,
        body,
        text,
    }
}

fn entry(amount: &str, remittance: &str) -> String {
    format!(
        "<Ntry><Amt Ccy=\"EUR\">{amount}</Amt><CdtDbtInd>CRDT</CdtDbtInd>\
         <BookgDt><Dt>2026-01-15</Dt></BookgDt><AcctSvcrRef>BANKREF-1</AcctSvcrRef>\
         <NtryDtls><TxDtls><RmtInf><Ustrd>{remittance}</Ustrd></RmtInf></TxDtls></NtryDtls>\
         </Ntry>"
    )
}

fn camt(id: &str, entries: &str, padding: usize) -> Vec<u8> {
    let pad = " ".repeat(padding);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Document xmlns=\"{NAMESPACE}\">\
         <BkToCstmrStmt><Stmt><Id>{id}</Id><Acct><Id><IBAN>BE68539007547034</IBAN></Id></Acct>\
         {entries}</Stmt>{pad}</BkToCstmrStmt></Document>"
    )
    .into_bytes()
}

async fn invoice(db: &Db, org: &Value, number: &str) -> String {
    let sql = "WITH client AS (INSERT INTO clients (organization_id, kind, name) \
               VALUES ($1::uuid, 'company', 'Fictional Buyer BV') RETURNING id) \
               INSERT INTO documents (organization_id, kind, status, client_id, locale, number, \
               issue_date, seller, buyer, source_tax_exclusive, source_vat_total, source_payable) \
               SELECT $1::uuid, 'invoice', 'imported', id, 'nl', $2, DATE '2026-01-05', \
               '{}'::jsonb, '{}'::jsonb, 100, 21, 121 FROM client RETURNING id::text";
    let query = sqlx::query_scalar(sql)
        .bind(org.as_str().unwrap())
        .bind(number);
    query.fetch_one(db.pool()).await.unwrap()
}

async fn issued(db: &Db, org: &str, number: &str, related: &str, price: &str) -> String {
    let pool = db.pool();
    let sql = "INSERT INTO documents (organization_id, kind, client_id, locale, due_date, \
               related_document_id, relation) \
               SELECT $1::uuid, CASE WHEN $2 = '' THEN 'invoice' ELSE 'credit_note' END, id, \
               'nl', DATE '2026-02-01', NULLIF($2, '')::uuid, \
               CASE WHEN $2 = '' THEN NULL ELSE 'credits' END \
               FROM clients WHERE organization_id = $1::uuid LIMIT 1 RETURNING id";
    let query = sqlx::query_scalar(sql).bind(org).bind(related);
    let id: sqlx::types::Uuid = query.fetch_one(pool).await.unwrap();
    let sql = "INSERT INTO document_lines (organization_id, document_id, position, \
               description, quantity, unit, unit_price, vat_category, vat_basis_points) \
               VALUES ($1::uuid, $2, 1, 'Fictional work', 1, 'piece', $3::numeric, 'S', 2100)";
    let query = sqlx::query(sql).bind(org).bind(id).bind(price);
    query.execute(pool).await.unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let frozen = documents::freeze(&mut conn, id).await.unwrap();
    let sql = "UPDATE documents SET status = 'issued', number = $2, \
               issue_date = DATE '2026-01-05', seller = '{}'::jsonb, buyer = '{}'::jsonb, \
               frozen_totals = $3 WHERE id = $1";
    let query = sqlx::query(sql).bind(id).bind(number).bind(frozen);
    query.execute(&mut *conn).await.unwrap();
    id.to_string()
}

fn of(path: &str, id: &Value) -> String {
    format!("{path}/{}", id.as_str().unwrap())
}

#[tokio::test]
async fn every_route_succeeds_with_its_status() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let ann = User::register(&app, "ann@x.test").await;
    let first = invoice(test_db.db(), &ann.org, "F-2026-0001").await;
    let second = invoice(test_db.db(), &ann.org, "F-2026-0002").await;
    let entries = format!(
        "{}{}{}",
        entry("121.00", "F-2026-0001"),
        entry("121.00", "F-2026-0002"),
        entry("5.00", "fee")
    );
    let imported = ann
        .upload(XML, camt("S-1", &entries, 2 * 1024 * 1024))
        .await;
    let summary = imported.is(201)["statements"][0].clone();
    assert_eq!(summary["transactions"], 3);
    assert_eq!(summary["exact_matches"], 2);
    let listed = ann.go("GET", STATEMENTS, Value::Null).await;
    assert_eq!(listed.is(200)[0]["counts"]["unmatched"], 3);
    let page = ann.go("GET", TRANSACTIONS, Value::Null).await;
    let page = page.is(200).clone();
    assert_eq!(page["count"], 3);
    assert_eq!(page["items"][0]["suggestions"][0]["rule"], "exact");
    assert_eq!(page["items"][0]["auto_matchable"], true);
    let ids: Vec<Value> = (0..3).map(|i| page["items"][i]["id"].clone()).collect();
    let auto = format!("{}/auto-match", of(STATEMENTS, &summary["id"]));
    let result = ann.go("POST", &auto, Value::Null).await;
    assert_eq!(result.is(200)["matched"], json!([ids[0], ids[1]]));
    let reason = json!({ "reason": "Booked twice" });
    let unmatch = format!("{}/unmatch", of(TRANSACTIONS, &ids[1]));
    let reopened = ann.go("POST", &unmatch, reason.clone()).await;
    assert_eq!(reopened.is(200)["status"], "unmatched");
    let allocations = json!({ "allocations": [{ "document_id": second, "amount": "121.00" }] });
    let link = format!("{}/match", of(TRANSACTIONS, &ids[1]));
    let matched = ann.go("POST", &link, allocations.clone()).await;
    assert_eq!(matched.is(200)["status"], "matched");
    let ignore = format!("{}/ignore", of(TRANSACTIONS, &ids[2]));
    let ignored = ann.go("POST", &ignore, reason.clone()).await;
    assert_eq!(ignored.is(200)["ignore_reason"], "Booked twice");
    let uri = format!(
        "{TRANSACTIONS}?status=ignored&statement_id={}&limit=5&offset=0",
        summary["id"].as_str().unwrap()
    );
    let filtered = ann.go("GET", &uri, Value::Null).await;
    assert_eq!(filtered.is(200)["items"][0]["id"], ids[2]);
    ann.go("POST", &link, allocations)
        .await
        .fails(409, "transaction_not_open");
    ann.go("POST", &ignore, reason)
        .await
        .fails(409, "transaction_not_open");
    assert_ne!(first, second);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn imports_check_media_type_size_csrf_and_duplicates() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let ann = User::register(&app, "ann@x.test").await;
    let file = camt("S-1", &entry("1.00", "x"), 0);
    for wrong in [JSON, "text/plain"] {
        ann.upload(wrong, file.clone())
            .await
            .fails(415, "unsupported_media_type");
    }
    let auth = (ann.cookie.as_str(), "");
    send(&app, "POST", STATEMENTS, auth, Some((XML, file.clone())))
        .await
        .fails(403, "csrf_failed");
    let charset = format!("{XML}; charset=utf-8");
    ann.upload(&charset, file.clone()).await.is(201);
    ann.upload(XML, file)
        .await
        .fails(409, "statement_already_imported");
    ann.upload(XML, b"<Document/>".to_vec())
        .await
        .fails(400, "invalid_camt");
    let big = camt("S-2", &entry("1.00", "x"), 0);
    let padding = LIMIT - big.len();
    ann.upload(XML, camt("S-2", &entry("1.00", "x"), padding))
        .await
        .is(201);
    ann.upload(XML, vec![b' '; LIMIT + 1])
        .await
        .fails(413, "payload_too_large");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn unknown_ids_and_bad_input_are_refused() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let ann = User::register(&app, "ann@x.test").await;
    let reason = json!({ "reason": "x" });
    let allocations = json!({ "allocations": [{ "document_id": UNKNOWN, "amount": "1.00" }] });
    let unknown = json!(UNKNOWN);
    for (path, body) in [
        ("match", allocations.clone()),
        ("ignore", reason.clone()),
        ("unmatch", reason.clone()),
    ] {
        let uri = format!("{}/{path}", of(TRANSACTIONS, &unknown));
        ann.go("POST", &uri, body.clone())
            .await
            .fails(404, "not_found");
        let uri = format!("{TRANSACTIONS}/nope/{path}");
        ann.go("POST", &uri, body).await.fails(400, "invalid_id");
    }
    let auto = format!("{}/auto-match", of(STATEMENTS, &unknown));
    ann.go("POST", &auto, Value::Null)
        .await
        .fails(404, "not_found");
    ann.go(
        "POST",
        &format!("{STATEMENTS}/nope/auto-match"),
        Value::Null,
    )
    .await
    .fails(400, "invalid_id");
    let uri = format!("{TRANSACTIONS}?status=open");
    ann.go("GET", &uri, Value::Null)
        .await
        .fails(400, "invalid_status");
    ann.upload(XML, camt("S-1", &entry("1.00", "x"), 0))
        .await
        .is(201);
    let page = ann.go("GET", TRANSACTIONS, Value::Null).await;
    let id = page.is(200)["items"][0]["id"].clone();
    let link = format!("{}/match", of(TRANSACTIONS, &id));
    let wrong = json!({ "allocations": [{ "document_id": UNKNOWN, "amount": "0.99" }] });
    let reply = ann.go("POST", &link, wrong).await;
    reply.fails(422, "validation_failed");
    assert_eq!(
        reply.body["error"]["fields"][0]["code"],
        "allocation_mismatch"
    );
    let unmatch = format!("{}/unmatch", of(TRANSACTIONS, &id));
    ann.go("POST", &unmatch, reason)
        .await
        .fails(409, "transaction_not_open");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn signed_out_and_members_are_refused() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let ann = User::register(&app, "ann@x.test").await;
    let member = ann.join("member").await;
    let out = ann.signed_out();
    let unknown = json!(UNKNOWN);
    let reason = json!({ "reason": "x" });
    let allocations = json!({ "allocations": [] });
    let routes = [
        ("GET", STATEMENTS.to_string(), Value::Null),
        ("GET", TRANSACTIONS.to_string(), Value::Null),
        (
            "POST",
            format!("{}/match", of(TRANSACTIONS, &unknown)),
            allocations,
        ),
        (
            "POST",
            format!("{}/ignore", of(TRANSACTIONS, &unknown)),
            reason.clone(),
        ),
        (
            "POST",
            format!("{}/unmatch", of(TRANSACTIONS, &unknown)),
            reason,
        ),
        (
            "POST",
            format!("{}/auto-match", of(STATEMENTS, &unknown)),
            Value::Null,
        ),
    ];
    for (method, uri, body) in routes {
        let refused = out.go(method, &uri, body.clone()).await;
        refused.fails(401, "unauthorized");
        let denied = member.go(method, &uri, body).await;
        denied.fails(403, "permission_denied");
    }
    let file = camt("S-1", &entry("1.00", "x"), 0);
    out.upload(XML, file.clone())
        .await
        .fails(401, "unauthorized");
    member
        .upload(XML, file)
        .await
        .fails(403, "permission_denied");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_refund_debit_is_suggested_through_its_credit_note() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let ann = User::register(&app, "ann@example.com").await;
    let org = ann.org.as_str().unwrap();
    invoice(db, &ann.org, "F-2026-0002").await;
    let paid = issued(db, org, "F-2026-0001", "", "100.00").await;
    let payment = json!({ "amount": "121.00", "paid_on": "2026-01-10",
                          "method": "bank_transfer" });
    let uri = format!("/api/v1/documents/{paid}/payments");
    ann.go("POST", &uri, payment).await.is(201);
    issued(db, org, "C-2026-0001", &paid, "-100.00").await;
    let refund = entry("121.00", "Refund C-2026-0001").replace("CRDT", "DBIT");
    let entries = format!("{refund}{}", entry("121.00", "F-2026-0002"));
    ann.upload(XML, camt("S-1", &entries, 0)).await.is(201);
    let page = ann.go("GET", TRANSACTIONS, Value::Null).await;
    let items = page.is(200)["items"].clone();
    assert_eq!(items[0]["amount"], "-121.00");
    let found = &items[0]["suggestions"];
    assert_eq!(found.as_array().unwrap().len(), 1);
    assert_eq!(found[0]["rule"], "exact");
    assert_eq!(found[0]["document_id"], paid.as_str());
    assert_eq!(found[0]["number"], "F-2026-0001");
    assert_eq!(found[0]["credit_note_number"], "C-2026-0001");
    assert_eq!(items[0]["auto_matchable"], true);
    let normal = &items[1]["suggestions"][0];
    assert_eq!(normal["rule"], "exact");
    assert_eq!(normal["number"], "F-2026-0002");
    assert!(normal["credit_note_number"].is_null());
    assert!(
        normal
            .as_object()
            .unwrap()
            .contains_key("credit_note_number")
    );
    test_db.drop_db().await.unwrap();
}
