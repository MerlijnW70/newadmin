#![cfg(test)]

use commands::Batch;
use db::TestDb;
use kernel::{Actor, ActorKind, AppError, MembershipRole as R, Permission, TenantId, UserId};
use serde_json::{Value, json};
use sqlx::types::Uuid;
use tools::{ClientIdInput, Effect, dispatch, dispatch_in, input_schema, tool};

async fn setup() -> (TestDb, TenantId, Actor, Uuid) {
    let test_db = TestDb::create().await.unwrap();
    let pool = test_db.db().pool();
    let sql = "INSERT INTO organizations (name, slug) VALUES ('Alpha', 'alpha') RETURNING id";
    let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
    let sql = "INSERT INTO users (email, display_name) \
               VALUES ('owner@example.com', 'Owner') RETURNING id";
    let user: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
    let sql = "INSERT INTO clients (organization_id, kind, name) \
               VALUES ($1, 'company', 'Fictional Buyer BV') RETURNING id";
    let client: Uuid = sqlx::query_scalar(sql)
        .bind(org)
        .fetch_one(pool)
        .await
        .unwrap();
    let actor = Actor {
        user_id: UserId::from_uuid(user),
        kind: ActorKind::Human,
    };
    (test_db, TenantId::from_uuid(org), actor, client)
}

#[test]
fn contact_tools_are_registered_with_their_effect_and_permission() {
    let list = tool("contacts.list").unwrap();
    assert_eq!(list.effect, Effect::Read);
    assert_eq!(list.permission, Permission::ClientsRead);
    let expected = json!({
        "type": "object",
        "required": ["client_id"],
        "properties": { "client_id": { "type": "string", "format": "uuid" } },
    });
    assert_eq!(input_schema::<ClientIdInput>(), expected);
    assert_eq!(list.input_schema, expected);
    let names = [
        "contacts.add",
        "contacts.update",
        "contacts.remove",
        "contacts.make_primary",
    ];
    for name in names {
        let spec = tool(name).unwrap();
        assert_eq!(spec.effect, Effect::Write, "{name}");
        assert!(!spec.auto_allowed, "{name}");
        assert_eq!(spec.permission, Permission::ClientsWrite, "{name}");
    }
    let add = &tool("contacts.add").unwrap().input_schema;
    assert_eq!(add["required"], json!(["client_id", "input"]));
    assert_eq!(
        add["properties"]["input"],
        json!({ "$ref": "#/$defs/ContactInput" })
    );
    let input = &add["$defs"]["ContactInput"];
    assert_eq!(input["required"], json!(["name"]));
    assert!(input["properties"]["receives_reminders"].is_object());
}

#[tokio::test]
async fn contacts_are_added_and_listed_through_the_tools() {
    let (test_db, org, actor, client) = setup().await;
    let db = test_db.db();
    let input = json!({
        "client_id": client,
        "input": { "name": "Ann", "email": "ann@example.com", "receives_quotes": true },
    });
    let added = dispatch(db, actor, org, R::Owner, "contacts.add", input.clone()).await;
    let added = added.unwrap();
    assert_eq!(added["is_primary"], true);
    assert_eq!(added["receives_quotes"], true);
    let denied = dispatch(db, actor, org, R::ReadOnly, "contacts.add", input).await;
    assert_eq!(denied.unwrap_err().code(), "permission_denied");
    let query = json!({ "client_id": client });
    let listed = dispatch(db, actor, org, R::ReadOnly, "contacts.list", query.clone()).await;
    assert_eq!(listed.unwrap(), Value::Array(vec![added.clone()]));
    let missing = json!({ "client_id": Uuid::new_v4() });
    let unknown = dispatch(db, actor, org, R::Owner, "contacts.list", missing).await;
    assert_eq!(unknown, Err(AppError::NotFound));
    let mut batch = Batch::begin(db, actor, org, R::Owner).await.unwrap();
    let promote = json!({ "id": added["id"], "expected_version": 1 });
    let promoted = dispatch_in(&mut batch, "contacts.make_primary", promote).await;
    assert_eq!(promoted.unwrap()["version"], 2);
    let read = dispatch_in(&mut batch, "contacts.list", query).await;
    assert_eq!(read.unwrap_err().code(), "write_tool_required");
    batch.commit().await.unwrap();
    test_db.drop_db().await.unwrap();
}
