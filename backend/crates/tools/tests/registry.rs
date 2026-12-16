#![cfg(test)]

use std::collections::BTreeSet;

use bank::{IgnoreTransaction, LinkBankTransaction};
use clients::{
    AddContact, ArchiveClient, CreateClient, MakePrimaryContact, RemoveContact, RestoreClient,
    UpdateClient, UpdateContact,
};
use commands::Command;
use documents::{AddLine, CreateDocument, MoveLine, RemoveLine, UpdateHeader, UpdateLine};
use inbox::RecordInboxFields;
use invoicing::{AcceptQuote, ConvertQuote, CreditInvoice, DeclineQuote, IssueInvoice, SendQuote};
use kernel::{MembershipRole as R, Permission, role_allows};
use mail::SendDocumentMail;
use payments::{RecordPayment, VoidPayment};
use peppol::SendViaPeppol;
use reminders::DismissReminder;
use serde_json::{Value, json};
use tools::{Effect, IdInput, RemindersSend, Tool, ToolSpec, input_schema, registry, tools_for};

const NAMES: [&str; 43] = [
    "clients.list",
    "clients.get",
    "clients.create",
    "clients.update",
    "clients.archive",
    "clients.restore",
    "contacts.list",
    "contacts.add",
    "contacts.update",
    "contacts.remove",
    "contacts.make_primary",
    "documents.list",
    "documents.get",
    "documents.create",
    "documents.update_header",
    "documents.add_line",
    "documents.update_line",
    "documents.remove_line",
    "documents.move_line",
    "documents.issue",
    "documents.credit_invoice",
    "documents.convert_quote",
    "documents.send_quote",
    "documents.accept_quote",
    "documents.decline_quote",
    "payments.record",
    "payments.void",
    "payments.list",
    "receivables.list",
    "bank.list_transactions",
    "bank.match_transaction",
    "bank.ignore_transaction",
    "peppol.send",
    "peppol.transmissions",
    "inbox.list",
    "inbox.get",
    "inbox.record_fields",
    "mail.send_document",
    "mail.messages",
    "reminders.list",
    "reminders.send",
    "reminders.dismiss",
    "documents.price_history",
];

const READS: [(&str, Permission); 14] = [
    ("clients.list", Permission::ClientsRead),
    ("clients.get", Permission::ClientsRead),
    ("contacts.list", Permission::ClientsRead),
    ("documents.list", Permission::DocumentsRead),
    ("documents.get", Permission::DocumentsRead),
    ("payments.list", Permission::DocumentsRead),
    ("receivables.list", Permission::DocumentsRead),
    ("bank.list_transactions", Permission::InvoicesIssue),
    ("peppol.transmissions", Permission::DocumentsRead),
    ("inbox.list", Permission::DocumentsRead),
    ("inbox.get", Permission::DocumentsRead),
    ("mail.messages", Permission::DocumentsRead),
    ("reminders.list", Permission::DocumentsRead),
    ("documents.price_history", Permission::DocumentsRead),
];

const READ_ONLY: [&str; 13] = [
    "clients.list",
    "clients.get",
    "contacts.list",
    "documents.list",
    "documents.get",
    "payments.list",
    "receivables.list",
    "peppol.transmissions",
    "inbox.list",
    "inbox.get",
    "mail.messages",
    "reminders.list",
    "documents.price_history",
];

fn writes() -> Vec<(&'static str, Permission)> {
    vec![
        (CreateClient::NAME, CreateClient::PERMISSION),
        (UpdateClient::NAME, UpdateClient::PERMISSION),
        (ArchiveClient::NAME, ArchiveClient::PERMISSION),
        (RestoreClient::NAME, RestoreClient::PERMISSION),
        (AddContact::NAME, AddContact::PERMISSION),
        (UpdateContact::NAME, UpdateContact::PERMISSION),
        (RemoveContact::NAME, RemoveContact::PERMISSION),
        (MakePrimaryContact::NAME, MakePrimaryContact::PERMISSION),
        (CreateDocument::NAME, CreateDocument::PERMISSION),
        (UpdateHeader::NAME, UpdateHeader::PERMISSION),
        (AddLine::NAME, AddLine::PERMISSION),
        (UpdateLine::NAME, UpdateLine::PERMISSION),
        (RemoveLine::NAME, RemoveLine::PERMISSION),
        (MoveLine::NAME, MoveLine::PERMISSION),
        (IssueInvoice::NAME, IssueInvoice::PERMISSION),
        (CreditInvoice::NAME, CreditInvoice::PERMISSION),
        (ConvertQuote::NAME, ConvertQuote::PERMISSION),
        (SendQuote::NAME, SendQuote::PERMISSION),
        (AcceptQuote::NAME, AcceptQuote::PERMISSION),
        (DeclineQuote::NAME, DeclineQuote::PERMISSION),
        (RecordPayment::NAME, RecordPayment::PERMISSION),
        (VoidPayment::NAME, VoidPayment::PERMISSION),
        (LinkBankTransaction::NAME, LinkBankTransaction::PERMISSION),
        (IgnoreTransaction::NAME, IgnoreTransaction::PERMISSION),
        (SendViaPeppol::NAME, SendViaPeppol::PERMISSION),
        (RecordInboxFields::NAME, RecordInboxFields::PERMISSION),
        (SendDocumentMail::NAME, SendDocumentMail::PERMISSION),
        (RemindersSend::NAME, RemindersSend::PERMISSION),
        (DismissReminder::NAME, DismissReminder::PERMISSION),
    ]
}

fn tool(name: &str) -> &'static ToolSpec {
    tools::tool(name).unwrap()
}

fn names(specs: &[&ToolSpec]) -> Vec<&'static str> {
    specs.iter().map(|spec| spec.name).collect()
}

fn refs(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                match inner {
                    Value::String(text) if key == "$ref" => found.push(text.clone()),
                    _ => refs(inner, found),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| refs(item, found)),
        _ => {}
    }
}

fn assert_self_contained(name: &str, schema: &Value) {
    assert_eq!(schema["type"], "object", "{name}");
    assert!(!schema.to_string().contains("#/components/"), "{name}");
    let mut found = Vec::new();
    refs(schema, &mut found);
    for reference in found {
        let target = reference.strip_prefix("#/$defs/").unwrap();
        assert!(schema["$defs"][target].is_object(), "{name} {reference}");
    }
}

fn resolve<'a>(schema: &'a Value, node: &'a Value) -> &'a Value {
    let reference = node["$ref"].as_str().unwrap();
    &schema["$defs"][reference.strip_prefix("#/$defs/").unwrap()]
}

#[test]
fn the_registry_holds_exactly_the_thirty_one_tools_in_order() {
    let all: Vec<&ToolSpec> = registry().iter().collect();
    assert_eq!(names(&all), NAMES);
    let unique: BTreeSet<&str> = registry().iter().map(|spec| spec.name).collect();
    assert_eq!(unique.len(), 43);
    for spec in registry() {
        assert!(spec.description.ends_with('.'), "{}", spec.name);
        assert!(spec.description.len() > 20, "{}", spec.name);
    }
}

#[test]
fn write_tools_carry_their_command_name_and_permission() {
    let found: Vec<(&str, Permission)> = registry()
        .iter()
        .filter(|spec| spec.effect == Effect::Write)
        .map(|spec| (spec.name, spec.permission))
        .collect();
    assert_eq!(found, writes());
    assert_eq!(found.len(), 29);
    let reads: Vec<(&str, Permission)> = registry()
        .iter()
        .filter(|spec| spec.effect == Effect::Read)
        .map(|spec| (spec.name, spec.permission))
        .collect();
    assert_eq!(reads, READS);
}

#[test]
fn r1_only_the_non_final_write_tools_may_run_automatically() {
    let allowed: Vec<&str> = registry()
        .iter()
        .filter(|spec| spec.auto_allowed)
        .map(|spec| spec.name)
        .collect();
    assert_eq!(
        allowed,
        [
            "clients.create",
            "clients.update",
            "clients.archive",
            "clients.restore",
            "documents.create",
            "documents.update_header",
            "documents.add_line",
            "documents.update_line",
            "documents.remove_line",
            "documents.move_line",
            "documents.convert_quote",
            "payments.record",
        ]
    );
    let refused: Vec<&str> = registry()
        .iter()
        .filter(|spec| spec.effect == Effect::Write && !spec.auto_allowed)
        .map(|spec| spec.name)
        .collect();
    assert_eq!(
        refused,
        [
            "contacts.add",
            "contacts.update",
            "contacts.remove",
            "contacts.make_primary",
            "documents.issue",
            "documents.credit_invoice",
            "documents.send_quote",
            "documents.accept_quote",
            "documents.decline_quote",
            "payments.void",
            "bank.match_transaction",
            "bank.ignore_transaction",
            "peppol.send",
            "inbox.record_fields",
            "mail.send_document",
            "reminders.send",
            "reminders.dismiss",
        ]
    );
}

#[test]
fn effects_serialize_as_lowercase_words() {
    assert_eq!(serde_json::to_value(Effect::Read).unwrap(), json!("read"));
    assert_eq!(serde_json::to_value(Effect::Write).unwrap(), json!("write"));
}

#[test]
fn every_input_schema_is_self_contained() {
    for spec in registry() {
        assert_self_contained(spec.name, &spec.input_schema);
    }
}

#[test]
fn id_input_schema_is_a_plain_object_without_defs() {
    let expected = json!({
        "type": "object",
        "required": ["id"],
        "properties": { "id": { "type": "string", "format": "uuid" } },
    });
    assert_eq!(input_schema::<IdInput>(), expected);
    assert_eq!(tool("clients.get").input_schema, expected);
    assert_eq!(tool("documents.get").input_schema, expected);
    assert_eq!(tool("payments.list").input_schema, expected);
}

#[test]
fn create_client_requires_input_and_reaches_kind_and_name() {
    let schema = &tool("clients.create").input_schema;
    assert_eq!(schema["required"], json!(["input"]));
    assert_eq!(
        schema["properties"]["input"],
        json!({ "$ref": "#/$defs/ClientInput" })
    );
    let input = resolve(schema, &schema["properties"]["input"]);
    let required = input["required"].as_array().unwrap();
    for field in ["kind", "name"] {
        assert!(input["properties"][field].is_object(), "{field}");
        assert!(required.contains(&json!(field)), "{field}");
    }
    let address = resolve(schema, &input["properties"]["address"]);
    assert!(address["properties"]["country_code"].is_object());
}

#[test]
fn e1_add_line_reaches_line_input_and_its_nested_types() {
    let schema = &tool("documents.add_line").input_schema;
    assert_eq!(
        schema["properties"]["line"],
        json!({ "$ref": "#/$defs/LineInput" })
    );
    let line = resolve(schema, &schema["properties"]["line"]);
    let vat = resolve(schema, &line["properties"]["vat"]);
    assert!(vat["properties"]["basis_points"].is_object());
    let mut nested = Vec::new();
    refs(line, &mut nested);
    let nested: BTreeSet<String> = nested.into_iter().collect();
    let expected: BTreeSet<String> = [
        "#/$defs/LineVat",
        "#/$defs/PeriodInput",
        "#/$defs/TierInput",
        "#/$defs/TierMode",
    ]
    .map(String::from)
    .into();
    assert_eq!(nested, expected);
    for reference in nested {
        let target = reference.strip_prefix("#/$defs/").unwrap();
        let def = &schema["$defs"][target];
        assert!(
            def["properties"].is_object() || def["enum"].is_array(),
            "{target}"
        );
    }
    assert_eq!(
        schema["$defs"]["TierMode"]["enum"],
        json!(["unit", "package"])
    );
}

#[test]
fn header_tools_name_and_accept_the_subject_and_intro() {
    for name in ["documents.create", "documents.update_header"] {
        let spec = tool(name);
        assert!(spec.description.contains("subject"), "{name}");
        assert!(spec.description.contains("intro"), "{name}");
        let schema = &spec.input_schema;
        let header = resolve(schema, &schema["properties"]["header"]);
        let required = header["required"].as_array().unwrap();
        for field in ["subject", "intro"] {
            assert!(header["properties"][field].is_object(), "{name} {field}");
            assert!(!required.contains(&json!(field)), "{name} {field}");
        }
    }
}

#[test]
fn e2_issue_date_stays_optional() {
    let schema = &tool("documents.issue").input_schema;
    assert_eq!(schema["required"], json!(["id", "expected_version"]));
    assert!(schema["properties"]["issue_date"].is_object());
    let id = "67e55044-10b1-426f-9247-bb680e5fe0c8";
    let input = json!({ "id": id, "expected_version": 3 });
    let issue: IssueInvoice = serde_json::from_value(input).unwrap();
    assert_eq!(issue.issue_date, None);
    assert_eq!(issue.expected_version, 3);
}

#[test]
fn read_only_gets_only_the_read_tools() {
    let tools = tools_for(R::ReadOnly);
    assert!(tools.iter().all(|spec| spec.effect == Effect::Read));
    let readable = READS
        .iter()
        .filter(|(_, permission)| *permission != Permission::InvoicesIssue);
    let expected: Vec<&str> = readable.map(|(name, _)| *name).collect();
    assert_eq!(expected, READ_ONLY);
    assert_eq!(names(&tools), READ_ONLY);
}

#[test]
fn lookup_finds_every_tool_by_its_name_and_nothing_else() {
    for spec in registry() {
        assert_eq!(tools::tool(spec.name), Some(spec));
    }
    for name in [
        "",
        "clients",
        "clients.list ",
        "Clients.list",
        "unknown.tool",
    ] {
        assert_eq!(tools::tool(name), None, "{name}");
    }
}

#[test]
fn owner_gets_all_thirty_one() {
    assert_eq!(names(&tools_for(R::Owner)), NAMES);
}

#[test]
fn bookkeeper_gets_what_its_role_allows() {
    let tools = names(&tools_for(R::Bookkeeper));
    let expected: Vec<&str> = registry()
        .iter()
        .filter(|spec| role_allows(R::Bookkeeper, spec.permission))
        .map(|spec| spec.name)
        .collect();
    assert_eq!(tools, expected);
    assert_eq!(
        tools,
        [
            "clients.list",
            "clients.get",
            "contacts.list",
            "documents.list",
            "documents.get",
            "documents.issue",
            "documents.credit_invoice",
            "payments.record",
            "payments.void",
            "payments.list",
            "receivables.list",
            "bank.list_transactions",
            "bank.match_transaction",
            "bank.ignore_transaction",
            "peppol.send",
            "peppol.transmissions",
            "inbox.list",
            "inbox.get",
            "mail.send_document",
            "mail.messages",
            "reminders.list",
            "reminders.send",
            "reminders.dismiss",
            "documents.price_history",
        ]
    );
}

#[test]
fn r1_exactly_the_reads_of_outside_text_declare_third_party_text() {
    let flagged: Vec<&str> = registry()
        .iter()
        .filter(|spec| spec.third_party_text)
        .map(|spec| spec.name)
        .collect();
    assert_eq!(
        flagged,
        [
            "payments.list",
            "bank.list_transactions",
            "inbox.list",
            "inbox.get",
        ]
    );
    for spec in registry().iter().filter(|spec| spec.third_party_text) {
        assert_eq!(spec.effect, Effect::Read, "{}", spec.name);
    }
}
