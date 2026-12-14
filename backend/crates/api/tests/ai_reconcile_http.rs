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

const RECONCILE: &str = "/api/v1/ai/reconcile";
const STATEMENTS: &str = "/api/v1/bank/statements";
const TRANSACTIONS: &str = "/api/v1/bank/transactions";
const NAMESPACE: &str = "urn:iso:std:iso:20022:tech:xsd:camt.053.001.02";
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
            app: self.app.clone(),
            cookie: String::new(),
            csrf: String::new(),
            org: self.org.clone(),
        }
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        let auth = (self.cookie.as_str(), self.csrf.as_str());
        let body = (!body.is_null()).then(|| ("application/json", body.to_string().into_bytes()));
        send(&self.app, method, uri, auth, body).await
    }

    async fn reconcile(&self, statement: &Value) -> Reply {
        let body = json!({ "statement_id": statement });
        self.go("POST", RECONCILE, body).await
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
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Reply {
        status,
        cookies,
        body,
    }
}

fn camt() -> Vec<u8> {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Document xmlns=\"{NAMESPACE}\">\
         <BkToCstmrStmt><Stmt><Id>S-1</Id><Acct><Id><IBAN>BE68539007547034</IBAN></Id></Acct>\
         <Ntry><Amt Ccy=\"EUR\">77.00</Amt><CdtDbtInd>CRDT</CdtDbtInd>\
         <BookgDt><Dt>2026-01-15</Dt></BookgDt><AcctSvcrRef>BANKREF-1</AcctSvcrRef>\
         <NtryDtls><TxDtls><RmtInf><Ustrd>Order 77 workshop</Ustrd></RmtInf></TxDtls>\
         </NtryDtls></Ntry></Stmt></BkToCstmrStmt></Document>"
    )
    .into_bytes()
}

#[tokio::test]
async fn r5_reconcile_answers_200_401_403_404_and_409() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let auth = (owner.cookie.as_str(), owner.csrf.as_str());
    let upload = send(
        &app,
        "POST",
        STATEMENTS,
        auth,
        Some(("application/xml", camt())),
    )
    .await;
    let statement = upload.is(201)["statements"][0]["id"].clone();
    let member = owner.join("member").await;
    owner
        .signed_out()
        .reconcile(&statement)
        .await
        .fails(401, "unauthorized");
    member
        .reconcile(&statement)
        .await
        .fails(403, "permission_denied");
    owner
        .reconcile(&json!(UNKNOWN))
        .await
        .fails(404, "not_found");
    let reply = owner.reconcile(&statement).await;
    let body = reply.is(200);
    assert_eq!(
        (body["mode"].as_str(), body["model"].as_str()),
        (Some("demo"), Some("demo"))
    );
    assert_eq!(body["reply"], DEMO_NL);
    assert_eq!(body["proposal"], Value::Null);
    assert_eq!(body["rounds"], 1);
    let query = format!(
        "{TRANSACTIONS}?statement_id={}",
        statement.as_str().unwrap()
    );
    let page = owner.go("GET", &query, Value::Null).await;
    let transaction = page.is(200)["items"][0]["id"].as_str().unwrap().to_string();
    let ignore = format!("{TRANSACTIONS}/{transaction}/ignore");
    let reason = json!({ "reason": "Private transfer" });
    owner.go("POST", &ignore, reason).await.is(200);
    owner
        .reconcile(&statement)
        .await
        .fails(409, "nothing_to_reconcile");
    test_db.drop_db().await.unwrap();
}
