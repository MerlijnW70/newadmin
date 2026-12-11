#![cfg(test)]

use db::{Db, TestDb};
use inbox::store::PEPPOL;
use inbox::ubl_read::XML_INVALID;
use inbox::{Arrival, NewInboxDocument, read_document, receive};
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, Permission, TenantId, UserId};
use serde_json::{Value, json};
use sqlx::types::Uuid;
use tools::{Effect, INVALID_TOOL_INPUT, InboxGet, InboxList, ReadQuery, dispatch, registry};

const INVOICE_XML: &str = include_str!("../../inbox/tests/fixtures/supplier-invoice.xml");

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
    received: Uuid,
    invalid: Uuid,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Alpha', 'alpha') RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) \
                   VALUES ('reader@example.com', 'Reader') RETURNING id";
        let user: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let org = TenantId::from_uuid(org);
        let document = read_document(INVOICE_XML).unwrap();
        let received = NewInboxDocument {
            source: PEPPOL,
            external_id: "good.xml",
            raw: INVOICE_XML,
            arrival: Arrival::Read {
                document: &document,
                failures: Vec::new(),
            },
        };
        let received = receive(test_db.db(), org, &received)
            .await
            .unwrap()
            .unwrap();
        let invalid = NewInboxDocument {
            source: PEPPOL,
            external_id: "bad.xml",
            raw: "<Invoice>",
            arrival: Arrival::Invalid { code: XML_INVALID },
        };
        let invalid = receive(test_db.db(), org, &invalid).await.unwrap().unwrap();
        World {
            test_db,
            org,
            user: UserId::from_uuid(user),
            received,
            invalid,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn call(&self, name: &str, input: Value) -> AppResult<Value> {
        let ai = Actor {
            user_id: self.user,
            kind: ActorKind::Ai,
        };
        dispatch(self.db(), ai, self.org, R::ReadOnly, name, input).await
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn ids(page: &Value) -> Vec<Value> {
    let documents = page["documents"].as_array().unwrap();
    documents.iter().map(|row| row["id"].clone()).collect()
}

#[test]
fn r8_the_inbox_tools_are_reads_registered_last() {
    assert_eq!(
        [InboxList::NAME, InboxGet::NAME],
        ["inbox.list", "inbox.get"]
    );
    assert_eq!(InboxList::PERMISSION, Permission::DocumentsRead);
    assert_eq!(InboxGet::PERMISSION, Permission::DocumentsRead);
    let specs = &registry()[29..31];
    let names: Vec<&str> = specs.iter().map(|spec| spec.name).collect();
    assert_eq!(names, ["inbox.list", "inbox.get"]);
    for spec in specs {
        let shape = (spec.effect, spec.permission, spec.auto_allowed);
        assert_eq!(shape, (Effect::Read, Permission::DocumentsRead, false));
    }
    let list = &specs[0].input_schema;
    assert_eq!(list["type"], "object");
    assert!(list["properties"].get("status").is_some(), "{list}");
    assert_eq!(list["properties"].as_object().unwrap().len(), 1);
    assert!(
        list.get("required")
            .is_none_or(|required| required == &json!([]))
    );
    let get = &specs[1].input_schema;
    assert_eq!(get["required"], json!(["id"]));
    assert_eq!(get["properties"]["id"]["format"], "uuid");
}

#[tokio::test]
async fn r8_inbox_list_filters_by_status_and_never_exposes_raw() {
    let w = World::new().await;
    let all = w.call("inbox.list", json!({})).await.unwrap();
    assert_eq!(ids(&all), [json!(w.invalid), json!(w.received)]);
    assert_eq!(all["next_cursor"], Value::Null);
    let text = all.to_string();
    assert!(!text.contains("\"raw\""), "{text}");
    assert!(!text.contains("<Invoice"), "{text}");
    let invalid = w
        .call("inbox.list", json!({ "status": "invalid" }))
        .await
        .unwrap();
    assert_eq!(ids(&invalid), [json!(w.invalid)]);
    assert_eq!(invalid["documents"][0]["error_code"], XML_INVALID);
    let received = w.call("inbox.list", json!({ "status": "received" })).await;
    let received = received.unwrap();
    assert_eq!(ids(&received), [json!(w.received)]);
    assert_eq!(received["documents"][0]["payable_cents"], 30311);
    let bad = w.call("inbox.list", json!({ "status": "booked" })).await;
    assert_eq!(bad.unwrap_err().code(), INVALID_TOOL_INPUT);
    w.drop().await;
}

#[tokio::test]
async fn r8_inbox_get_returns_the_parsed_document_without_raw() {
    let w = World::new().await;
    let found = w
        .call("inbox.get", json!({ "id": w.received }))
        .await
        .unwrap();
    assert_eq!(found["id"], json!(w.received));
    assert_eq!(found["number"], "SUP-2026-0101");
    assert_eq!(found["supplier_vat"], "BE0123456749");
    assert_eq!(found["lines"].as_array().unwrap().len(), 2);
    assert_eq!(
        found["lines"][1]["description"],
        "Fictional licence & support"
    );
    assert!(found.get("raw").is_none(), "{found}");
    assert!(!found.to_string().contains("<Invoice"));
    let missing = w.call("inbox.get", json!({ "id": Uuid::new_v4() })).await;
    assert_eq!(missing.unwrap_err().code(), "not_found");
    let bad = w.call("inbox.get", json!({})).await;
    assert_eq!(bad.unwrap_err().code(), INVALID_TOOL_INPUT);
    w.drop().await;
}
