use config::OauthIssuer;
use db::{Db, TestDb};
use kernel::{TenantId, UserId};
use oauth::{Approval, AuthorizeRejection, Params, authorize, register};
use serde_json::json;
use sqlx::types::Uuid;

pub const CB: &str = "https://client.example.com/cb";
pub const ORIGIN: &str = "https://app.example.com";
pub const CHALLENGE: &str = "eU7O5rW4UKOqHRXyzCQ7jH9VrDiq-4cy0kaqrdwPwH8";
pub const ISS: &str = "iss=https%3A%2F%2Fapp.example.com";

pub struct World {
    pub test: TestDb,
    pub client_id: String,
    pub org: TenantId,
    pub user: UserId,
}

impl World {
    pub async fn new() -> World {
        let test = TestDb::create().await.unwrap();
        let metadata = json!({
            "client_name": "Fictional Desktop",
            "redirect_uris": [CB, "http://127.0.0.1/cb", "https://client.example.com/q?t=1"],
        });
        let ip = "192.0.2.10".parse().unwrap();
        let client = register(test.db(), &metadata, ip).await.unwrap();
        let sql =
            "INSERT INTO organizations (name, slug) VALUES ('Fictional', 'fictional') RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql)
            .fetch_one(test.db().pool())
            .await
            .unwrap();
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@example.com', 'Ann') RETURNING id";
        let user: Uuid = sqlx::query_scalar(sql)
            .fetch_one(test.db().pool())
            .await
            .unwrap();
        let sql =
            "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, 'owner')";
        sqlx::query(sql)
            .bind(org)
            .bind(user)
            .execute(test.db().pool())
            .await
            .unwrap();
        World {
            test,
            client_id: client.client_id,
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
        }
    }

    pub fn db(&self) -> &Db {
        self.test.db()
    }

    pub fn valid(&self) -> Vec<(&'static str, String)> {
        vec![
            ("client_id", self.client_id.clone()),
            ("redirect_uri", CB.into()),
            ("response_type", "code".into()),
            ("code_challenge", CHALLENGE.into()),
            ("code_challenge_method", "S256".into()),
            ("scope", "tools:read tools:propose".into()),
            ("resource", format!("{ORIGIN}/mcp")),
            ("state", "st-1".into()),
        ]
    }

    pub async fn ask(
        &self,
        pairs: Vec<(&'static str, String)>,
    ) -> Result<String, AuthorizeRejection> {
        let pairs = pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        authorize(self.db(), &OauthIssuer::new(ORIGIN), &Params::new(pairs)).await
    }

    pub async fn changed(
        &self,
        name: &str,
        value: Option<&str>,
    ) -> Result<String, AuthorizeRejection> {
        let mut pairs: Vec<_> = self
            .valid()
            .into_iter()
            .filter(|(k, _)| *k != name)
            .collect();
        if let Some(value) = value {
            let key = self
                .valid()
                .into_iter()
                .find(|(k, _)| *k == name)
                .unwrap()
                .0;
            pairs.push((key, value.to_string()));
        }
        self.ask(pairs).await
    }

    pub async fn request(&self) -> Uuid {
        let location = self.ask(self.valid()).await.unwrap();
        let id = location
            .strip_prefix(&format!("{ORIGIN}/oauth/consent?request="))
            .unwrap();
        Uuid::parse_str(id).unwrap()
    }

    pub fn approval(&self) -> Approval {
        Approval {
            user: self.user,
            organization: self.org,
            scopes: None,
            tool_allowlist: None,
        }
    }

    pub async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    pub async fn drop(self) {
        self.test.drop_db().await.unwrap();
    }
}
