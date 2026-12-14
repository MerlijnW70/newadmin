#![cfg(test)]

use commands::execute;
use db::{Db, TestDb};
use inbox::record::RECORD_COMMAND;
use inbox::store::PEPPOL;
use inbox::ubl_read::XML_INVALID;
use inbox::{Arrival, NewInboxDocument, UploadInboxDocument, read_document, receive};
use kernel::{
    Actor, ActorKind, AppError, AppResult, MembershipRole as R, Permission, TenantId, UserId,
};
use proposals::{ToolAutonomyInput, UpdateAutonomy};
use serde_json::{Value, json};
use sqlx::types::Uuid;
use tools::{
    Effect, INVALID_TOOL_INPUT, InboxGet, InboxList, ReadQuery, ToolSpec, dispatch, registry, tool,
};

const INVOICE_XML: &str = include_str!("../../inbox/tests/fixtures/supplier-invoice.xml");
const PDF: &[u8] = include_bytes!("../../inbox/tests/fixtures/tiny.pdf");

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
    let specs: Vec<&ToolSpec> = registry()
        .iter()
        .filter(|spec| spec.name.starts_with("inbox.") && spec.effect == Effect::Read)
        .collect();
    let names: Vec<&str> = specs.iter().map(|spec| spec.name).collect();
    assert_eq!(names, ["inbox.list", "inbox.get"]);
    for spec in &specs {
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
    assert_eq!(invalid["documents"][0]["error_code"], XML_INVALID.as_str());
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

fn manual_fields() -> Value {
    json!({
        "kind": "credit_note",
        "number": "CN-2026-0007",
        "issue_date": "2026-07-01",
        "due_date": null,
        "currency": "EUR",
        "supplier_name": "Fictional Supplier BV",
        "supplier_vat": null,
        "supplier_coc": null,
        "payee_iban": null,
        "lines": [{ "description": "Fictional refund", "quantity": "1", "line_extension_cents": 500 }],
        "line_extension_cents": 500,
        "tax_exclusive_cents": 500,
        "tax_cents": 105,
        "tax_inclusive_cents": 605,
        "payable_cents": 605,
    })
}

#[tokio::test]
async fn r4_record_fields_is_a_write_tool_that_is_never_autonomous() {
    let w = World::new().await;
    let spec = tool(RECORD_COMMAND).unwrap();
    assert_eq!(spec.name, "inbox.record_fields");
    let shape = (spec.effect, spec.permission, spec.auto_allowed);
    assert_eq!(shape, (Effect::Write, Permission::DocumentsWrite, false));
    assert_eq!(spec.input_schema["required"], json!(["inbox_id", "fields"]));
    let human = Actor {
        user_id: w.user,
        kind: ActorKind::Human,
    };
    let upload = UploadInboxDocument::new(Some("scan.pdf".into()), PDF.to_vec());
    let pending = execute(w.db(), human, w.org, R::Owner, upload)
        .await
        .unwrap();
    let input = json!({ "inbox_id": pending.id, "fields": manual_fields() });
    let denied = w.call(RECORD_COMMAND, input.clone()).await;
    assert_eq!(denied.unwrap_err().code(), "permission_denied");
    let recorded = dispatch(
        w.db(),
        human,
        w.org,
        R::Member,
        RECORD_COMMAND,
        input.clone(),
    );
    let recorded = recorded.await.unwrap();
    assert_eq!(recorded["status"], "received");
    assert_eq!(recorded["fields_source"], "manual");
    assert_eq!(recorded["kind"], "credit_note");
    assert_eq!(recorded["payable_cents"], 605);
    let again = dispatch(w.db(), human, w.org, R::Member, RECORD_COMMAND, input).await;
    assert_eq!(again.unwrap_err().code(), "inbox_fields_not_pending");
    let autonomous = ToolAutonomyInput {
        tool: RECORD_COMMAND.into(),
        level: "autonomous".into(),
        max_amount: None,
        max_amount_per_day: None,
    };
    let update = UpdateAutonomy {
        expected_version: 0,
        deadline_days: 3,
        tools: vec![autonomous],
    };
    let refused = execute(w.db(), human, w.org, R::Owner, update).await;
    let Err(AppError::Validation { fields }) = refused else {
        panic!("expected Err(AppError::Validation), got {refused:?}")
    };
    let codes: Vec<(&str, &str)> = fields
        .iter()
        .map(|f| (f.field.as_str(), f.code.as_str()))
        .collect();
    assert_eq!(codes, [("tools[0].level", "approval_required")]);
    w.drop().await;
}
