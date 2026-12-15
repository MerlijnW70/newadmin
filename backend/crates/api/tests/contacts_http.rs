#![cfg(test)]

use axum::Router;
use db::TestDb;
use serde_json::{Value, json};

#[path = "support/auth_client.rs"]
pub mod auth_client;

use auth_client::{NO, Reply, app, go, register};

const CLIENTS: &str = "/api/v1/clients";

struct Owner {
    app: Router,
    cookie: String,
    csrf: String,
}

impl Owner {
    async fn new(app: &Router) -> Owner {
        let reply = register(app, "owner@example.com").await;
        assert_eq!(reply.status, 201, "{}", reply.text);
        Owner {
            app: app.clone(),
            cookie: reply.session(),
            csrf: reply.cookie("csrf"),
        }
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        go(&self.app, method, uri, &self.cookie, &self.csrf, body).await
    }

    async fn ok(&self, method: &str, uri: &str, body: Value, status: u16) -> Value {
        let reply = self.go(method, uri, body).await;
        assert_eq!(reply.status, status, "{}", reply.text);
        reply.body
    }

    async fn client(&self, name: &str) -> String {
        let body = json!({ "kind": "company", "name": name });
        let created = self.ok("POST", CLIENTS, body, 201).await;
        format!("{CLIENTS}/{}", created["id"].as_str().unwrap())
    }
}

fn contact_uri(client: &str, contact: &Value) -> String {
    format!("{client}/contacts/{}", contact["id"].as_str().unwrap())
}

#[tokio::test]
async fn r4_contacts_are_managed_under_their_client() {
    let test_db = TestDb::create().await.unwrap();
    let owner = Owner::new(&app(test_db.db())).await;
    let client = owner.client("Fictional Bakery BV").await;
    let contacts = format!("{client}/contacts");
    let ann = json!({ "name": "Ann", "email": "Ann@Example.com", "receives_invoices": true });
    let ann = owner.ok("POST", &contacts, ann, 201).await;
    assert_eq!(ann["is_primary"], true);
    assert_eq!(ann["email"], "ann@example.com");
    let bob = owner
        .ok("POST", &contacts, json!({ "name": "Bob" }), 201)
        .await;
    assert_eq!(bob["is_primary"], false);
    let listed = owner.ok("GET", &contacts, NO, 200).await;
    assert_eq!(listed, json!([ann.clone(), bob.clone()]));
    let detail = owner.ok("GET", &client, NO, 200).await;
    assert_eq!(detail["contacts"], listed);
    let page = owner.ok("GET", &format!("{CLIENTS}?q=bob"), NO, 200).await;
    assert_eq!(page["clients"][0]["name"], "Fictional Bakery BV");
    assert_eq!(page["clients"][0].get("contacts"), None);
    let role = json!({ "version": 1, "contact": { "name": "Bob", "receives_quotes": true } });
    let refused = owner.go("PUT", &contact_uri(&client, &bob), role).await;
    refused.fails(422, "validation_failed");
    assert_eq!(
        refused.body["error"]["fields"][0]["code"],
        "contact_role_needs_email"
    );
    let change = json!({ "version": 1, "contact": { "name": "Bob", "job_title": "Buyer" } });
    let bob = owner
        .ok("PUT", &contact_uri(&client, &bob), change, 200)
        .await;
    assert_eq!(
        (bob["job_title"].clone(), bob["version"].clone()),
        (json!("Buyer"), json!(2))
    );
    let remove = format!("{}?version=1", contact_uri(&client, &ann));
    owner
        .go("DELETE", &remove, NO)
        .await
        .fails(409, "primary_contact_required");
    let primary = format!("{}/primary", contact_uri(&client, &bob));
    let bob = owner
        .ok("POST", &primary, json!({ "version": 2 }), 200)
        .await;
    assert_eq!(
        (bob["is_primary"].clone(), bob["version"].clone()),
        (json!(true), json!(3))
    );
    let remove = format!("{}?version=2", contact_uri(&client, &ann));
    let removed = owner.ok("DELETE", &remove, NO, 200).await;
    assert_eq!(removed["id"], ann["id"]);
    let last = format!("{}?version=3", contact_uri(&client, &bob));
    owner.ok("DELETE", &last, NO, 200).await;
    assert_eq!(owner.ok("GET", &contacts, NO, 200).await, json!([]));
    assert_eq!(
        owner.ok("GET", &client, NO, 200).await.get("contacts"),
        None
    );
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_a_contact_is_only_reached_through_its_own_client() {
    let test_db = TestDb::create().await.unwrap();
    let owner = Owner::new(&app(test_db.db())).await;
    let first = owner.client("Fictional Mill").await;
    let second = owner.client("Fictional Works").await;
    let theirs = json!({ "name": "Cas" });
    let cas = owner
        .ok("POST", &format!("{second}/contacts"), theirs, 201)
        .await;
    let wrong = contact_uri(&first, &cas);
    let change = json!({ "version": 1, "contact": { "name": "Changed" } });
    owner
        .go("PUT", &wrong, change)
        .await
        .fails(404, "not_found");
    let remove = format!("{wrong}?version=1");
    owner
        .go("DELETE", &remove, NO)
        .await
        .fails(404, "not_found");
    let primary = format!("{wrong}/primary");
    let version = json!({ "version": 1 });
    owner
        .go("POST", &primary, version)
        .await
        .fails(404, "not_found");
    let bad = format!("{first}/contacts/not-a-uuid");
    let body = json!({ "version": 1, "contact": { "name": "Changed" } });
    owner.go("PUT", &bad, body).await.fails(400, "invalid_id");
    let unknown = format!("{CLIENTS}/{}/contacts", uuid::Uuid::new_v4());
    owner.go("GET", &unknown, NO).await.fails(404, "not_found");
    let listed = owner
        .ok("GET", &format!("{second}/contacts"), NO, 200)
        .await;
    assert_eq!(listed, json!([cas]));
    test_db.drop_db().await.unwrap();
}
