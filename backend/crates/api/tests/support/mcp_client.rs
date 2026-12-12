use crate::tool_names::listed_names;
use agents::CreateGrant;
use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request};
use commands::execute;
use config::{AppIdentity, Settings, WebauthnSettings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use kernel::{Actor, ActorKind, MembershipRole as R, TenantId, UserId};
use serde_json::{Value, json};
use sqlx::types::Uuid;
use tower::ServiceExt;

pub const NAME: &str = "Test App";
pub const JSON: &str = "application/json";

pub struct Reply {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Value,
    pub text: String,
}

impl Reply {
    pub fn is(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.text);
        &self.body
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(|value| value.to_str().unwrap())
    }
}

pub struct World {
    pub test_db: TestDb,
    pub org: TenantId,
    pub owner: UserId,
}

impl World {
    pub async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Fictional', 'fictional') \
                   RETURNING id";
        let org = sqlx::query_scalar(sql).fetch_one(test_db.db().pool()).await;
        let mut world = World {
            org: TenantId::from_uuid(org.unwrap()),
            owner: UserId::from_uuid(Uuid::nil()),
            test_db,
        };
        world.owner = world.member("owner@example.com", R::Owner).await;
        world
    }

    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub fn app(&self, pairs: &[(&str, &str)]) -> Router {
        let owned: Vec<(String, String)> = pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        let lookup = move |name: &str| {
            let found = owned.iter().find(|(key, _)| key == name);
            found.map(|(_, value)| value.clone())
        };
        let mut settings = Settings::from_lookup(&lookup).unwrap();
        settings.webauthn = WebauthnSettings::from_lookup(&lookup, NAME).unwrap();
        let identity = AppIdentity {
            name: NAME.into(),
            slug: "test-app".into(),
        };
        build_router(AppState::new(identity, settings, Some(self.db().clone())))
    }

    pub async fn member(&self, email: &str, role: R) -> UserId {
        let sql = "INSERT INTO users (email, display_name) VALUES ($1, $1) RETURNING id";
        let id = sqlx::query_scalar(sql)
            .bind(email)
            .fetch_one(self.db().pool());
        let user = UserId::from_uuid(id.await.unwrap());
        let sql = "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, $3)";
        sqlx::query(sql)
            .bind(self.org.as_uuid())
            .bind(user.as_uuid())
            .bind(role.as_str())
            .execute(self.db().pool())
            .await
            .unwrap();
        user
    }

    pub fn human(user: UserId) -> Actor {
        Actor {
            user_id: user,
            kind: ActorKind::Human,
        }
    }

    pub async fn grant(&self, user: UserId, role: R, scopes: &[&str]) -> (Uuid, String) {
        let input = CreateGrant {
            name: "Fictional agent".into(),
            scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
            tool_allowlist: None,
            expires_in_days: 30,
        };
        let created = execute(self.db(), World::human(user), self.org, role, input).await;
        let created = created.unwrap();
        (created.grant.id, created.token.encode())
    }

    pub async fn token(&self, scopes: &[&str]) -> String {
        self.grant(self.owner, R::Owner, scopes).await.1
    }

    pub async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

pub async fn send(app: &Router, method: &str, headers: &[(&str, &str)], body: &str) -> Reply {
    let mut builder = Request::builder().method(method).uri("/mcp");
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = builder.body(Body::from(body.to_string())).unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    Reply {
        status,
        headers,
        body,
        text,
    }
}

pub fn rpc(id: u64, method: &str, params: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

pub async fn post(app: &Router, token: &str, body: &str) -> Reply {
    let headers = [
        ("content-type", JSON),
        ("accept", "application/json, text/event-stream"),
        ("mcp-protocol-version", "2025-11-25"),
    ];
    post_with(app, token, &headers, body).await
}

pub async fn post_with(app: &Router, token: &str, extra: &[(&str, &str)], body: &str) -> Reply {
    let bearer = format!("Bearer {token}");
    let mut headers = vec![("authorization", bearer.as_str())];
    headers.extend_from_slice(extra);
    send(app, "POST", &headers, body).await
}

pub fn names(reply: &Reply) -> Vec<String> {
    listed_names(&reply.is(200)["result"]["tools"])
}

pub async fn ask(app: &Router, token: &str, method: &str, params: Value) -> Reply {
    post(app, token, &rpc(1, method, params)).await
}

pub fn create_client() -> Value {
    json!({
        "name": "clients.create",
        "arguments": { "input": { "kind": "company", "name": "Fictional Mill BV" } },
    })
}
