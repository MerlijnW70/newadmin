#![cfg(test)]

use api::openapi::openapi;
use serde_json::{Value, json};

fn schemas() -> Value {
    serde_json::to_value(openapi()).unwrap()["components"]["schemas"].clone()
}

fn reference(name: &str) -> Value {
    json!({ "$ref": format!("#/components/schemas/{name}") })
}

#[test]
fn r3_kind_status_and_relation_are_enums() {
    let schemas = schemas();
    let enums = [
        ("DocumentKind", json!(["quote", "invoice", "credit_note"])),
        (
            "DocumentStatus",
            json!([
                "draft", "sent", "accepted", "declined", "issued", "imported"
            ]),
        ),
        ("DocumentRelation", json!(["converted_from", "credits"])),
    ];
    for (name, values) in enums {
        let expected = json!({ "type": "string", "enum": values });
        assert_eq!(schemas[name], expected, "{name}");
    }
    assert!(schemas.get("Kind").is_none());
}

#[test]
fn r3_document_fields_refer_to_the_enums() {
    let schemas = schemas();
    let fields = [
        ("Document", "kind", "DocumentKind"),
        ("Document", "status", "DocumentStatus"),
        ("DocumentSummary", "kind", "DocumentKind"),
        ("DocumentSummary", "status", "DocumentStatus"),
        ("RelatedDocument", "kind", "DocumentKind"),
        ("RelatedDocument", "relation", "DocumentRelation"),
        ("CreditNoteEntry", "status", "DocumentStatus"),
        ("PriceEntry", "document_kind", "DocumentKind"),
        ("SeriesView", "kind", "DocumentKind"),
    ];
    for (schema, field, name) in fields {
        let found = &schemas[schema]["properties"][field];
        assert_eq!(found, &reference(name), "{schema}.{field}");
    }
}
