#![cfg(test)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use api::openapi::{OPENAPI_PATH, openapi, openapi_json};
use api::routes::mcp::MCP_PATH;
use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use config::identity::parse_identity;
use config::{AppIdentity, Settings};
use http_body_util::BodyExt;
use oauth::metadata::{
    AUTHORIZATION_SERVER_PATH, AUTHORIZE_PATH, PROTECTED_RESOURCE_MCP_PATH,
    PROTECTED_RESOURCE_PATH, REGISTER_PATH, REVOKE_PATH, TOKEN_PATH,
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[path = "support/operations.rs"]
mod operations;

use operations::{OPERATIONS, PUBLIC_PATHS};

const REGENERATE: &str =
    "cargo run --manifest-path backend/Cargo.toml -p server -- openapi contract/openapi.json";

fn repo_root() -> PathBuf {
    let dir = std::env::var("CARGO_MANIFEST_DIR")
        .expect("CARGO_MANIFEST_DIR is not set; run this test with cargo test");
    PathBuf::from(dir).join("../../..")
}

fn document() -> Value {
    serde_json::to_value(openapi()).unwrap()
}

fn operations(document: &Value) -> Vec<(String, String, Value)> {
    let mut found = Vec::new();
    for (path, item) in document["paths"].as_object().unwrap() {
        for (method, operation) in item.as_object().unwrap() {
            found.push((method.clone(), path.clone(), operation.clone()));
        }
    }
    found
}

fn security_names(operation: &Value) -> BTreeSet<String> {
    operation
        .get("security")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|requirement| requirement.as_object().unwrap().keys().cloned())
        .collect()
}

#[test]
fn checked_in_contract_matches_the_code() {
    let path = repo_root().join("contract/openapi.json");
    let text = std::fs::read_to_string(&path).unwrap();
    let checked_in: Value = serde_json::from_str(&text).unwrap();
    assert!(
        checked_in == document(),
        "contract/openapi.json is out of date; regenerate it with `{REGENERATE}`"
    );
    assert_eq!(
        text,
        openapi_json().unwrap(),
        "regenerate with `{REGENERATE}`"
    );
}

#[test]
fn json_is_pretty_with_one_trailing_newline() {
    let json = openapi_json().unwrap();
    assert!(json.starts_with("{\n  \"openapi\": \"3.1.0\",\n"));
    assert!(json.ends_with("}\n"));
    assert!(!json.ends_with("\n\n"));
    assert_eq!(serde_json::from_str::<Value>(&json).unwrap(), document());
}

#[test]
fn document_covers_exactly_the_listed_operations() {
    let found: BTreeSet<(String, String)> = operations(&document())
        .into_iter()
        .map(|(method, path, _)| (method, path))
        .collect();
    let expected: BTreeSet<(String, String)> = OPERATIONS
        .iter()
        .map(|(method, path)| (method.to_string(), path.to_string()))
        .collect();
    assert_eq!(found, expected);
    assert!(document()["paths"].get(OPENAPI_PATH).is_none());
}

#[test]
fn r6_the_mcp_endpoint_is_not_part_of_the_contract() {
    assert_eq!(MCP_PATH, "/mcp");
    let document = document();
    assert!(document["paths"].get(MCP_PATH).is_none());
    let paths = document["paths"].as_object().unwrap();
    assert!(paths.keys().all(|path| !path.contains("mcp")), "{paths:?}");
}

#[test]
fn r10_the_oauth_protocol_endpoints_are_not_part_of_the_contract() {
    let document = document();
    let paths = document["paths"].as_object().unwrap();
    for path in [AUTHORIZE_PATH, TOKEN_PATH, REGISTER_PATH, REVOKE_PATH] {
        assert!(!paths.contains_key(path), "{path}");
    }
    for path in [PROTECTED_RESOURCE_PATH, PROTECTED_RESOURCE_MCP_PATH] {
        assert!(!paths.contains_key(path), "{path}");
    }
    assert!(!paths.contains_key(AUTHORIZATION_SERVER_PATH));
    assert!(paths.keys().all(|path| !path.starts_with("/.well-known")));
    assert!(paths.keys().all(|path| !path.starts_with("/oauth/")));
    let request = "/api/v1/oauth/requests/{id}";
    assert!(paths.contains_key(request));
    assert!(paths.contains_key(&format!("{request}/decision")));
}

#[test]
fn every_operation_has_a_tag_and_a_default_error_response() {
    for (method, path, operation) in operations(&document()) {
        assert!(operation["tags"][0].is_string(), "{method} {path}");
        assert_eq!(
            operation["responses"]["default"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/ErrorResponse",
            "{method} {path}"
        );
    }
}

#[test]
fn session_routes_declare_the_cookie_and_writes_the_csrf_header() {
    for (method, path, operation) in operations(&document()) {
        let names = security_names(&operation);
        let expected: BTreeSet<String> = if PUBLIC_PATHS.contains(&path.as_str()) {
            BTreeSet::new()
        } else if path.starts_with("/api/v1/agent/") {
            ["agent_bearer".to_string()].into()
        } else if method == "get" {
            ["session_cookie".to_string()].into()
        } else {
            ["csrf_header".to_string(), "session_cookie".to_string()].into()
        };
        assert_eq!(names, expected, "{method} {path}");
    }
}

#[test]
fn security_schemes_are_the_session_cookie_csrf_header_and_agent_bearer() {
    assert_eq!(
        document()["components"]["securitySchemes"],
        json!({
            "session_cookie": { "type": "apiKey", "in": "cookie", "name": "session" },
            "csrf_header": { "type": "apiKey", "in": "header", "name": "x-csrf-token" },
            "agent_bearer": { "type": "http", "scheme": "bearer" },
        })
    );
}

#[test]
fn role_enum_is_exactly_the_five_roles() {
    assert_eq!(
        document()["components"]["schemas"]["MembershipRole"],
        json!({
            "type": "string",
            "enum": ["owner", "admin", "member", "bookkeeper", "readonly"],
        })
    );
}

#[test]
fn locale_enum_is_exactly_the_two_codes() {
    let schemas = &document()["components"]["schemas"];
    assert_eq!(
        schemas["Locale"],
        json!({ "type": "string", "enum": ["nl", "en"] })
    );
    let locale = json!({ "$ref": "#/components/schemas/Locale" });
    for (schema, field) in [
        ("AccountUser", "locale"),
        ("AccountOrganization", "default_locale"),
        ("Client", "document_locale"),
        ("UserLocale", "locale"),
        ("OrganizationLocale", "default_locale"),
        ("Document", "locale"),
        ("DocumentSummary", "locale"),
    ] {
        assert_eq!(schemas[schema]["properties"][field], locale, "{schema}");
    }
}

#[test]
fn unit_enum_is_exactly_the_fifteen_codes() {
    let schemas = &document()["components"]["schemas"];
    assert_eq!(
        schemas["Unit"],
        json!({
            "type": "string",
            "enum": [
                "piece", "hour", "day", "week", "month", "year", "kilometre", "metre",
                "square_metre", "cubic_metre", "kilogram", "litre", "lump_sum", "sheet", "set",
            ],
        })
    );
    assert_eq!(
        schemas["DocumentLine"]["properties"]["unit"],
        json!({ "$ref": "#/components/schemas/Unit" })
    );
    for (schema, field) in [
        ("DocumentLine", "quantity"),
        ("DocumentLine", "unit_price"),
        ("DocumentLine", "net"),
        ("DocumentTotals", "payable"),
        ("VatBreakdown", "tax"),
        ("DocumentSummary", "payable"),
    ] {
        let property = &schemas[schema]["properties"][field];
        assert_eq!(property["type"], "string", "{schema}.{field}");
    }
}

#[test]
fn info_is_neutral_and_names_the_production_cookie() {
    let document = document();
    assert_eq!(
        document["info"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["description", "title", "version"]
    );
    assert_eq!(document["info"]["title"], "api");
    assert_eq!(document["info"]["version"], env!("CARGO_PKG_VERSION"));
    let description = document["info"]["description"].as_str().unwrap();
    assert!(description.contains("`__Host-session`"));
    assert!(description.contains("`x-csrf-token`"));
}

#[test]
fn document_contains_no_product_name() {
    let path = repo_root().join("app.toml");
    let identity = parse_identity(&std::fs::read_to_string(&path).unwrap(), &path).unwrap();
    let json = openapi_json().unwrap();
    assert!(!json.contains(&identity.name), "{}", identity.name);
    assert!(!json.to_lowercase().contains(&identity.name.to_lowercase()));
}

fn assert_no_examples(value: &Value) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                assert!(
                    !["example", "examples", "default"].contains(&key.as_str()),
                    "{key}"
                );
                assert_no_examples(inner);
            }
        }
        Value::Array(items) => items.iter().for_each(assert_no_examples),
        _ => {}
    }
}

#[test]
fn document_contains_no_example_secrets() {
    let document = document();
    assert_no_examples(&document["components"]);
    for (_, _, mut operation) in operations(&document) {
        if let Some(responses) = operation
            .get_mut("responses")
            .and_then(Value::as_object_mut)
        {
            responses.remove("default");
        }
        assert_no_examples(&operation);
    }
    let json = openapi_json().unwrap();
    assert!(!json.contains("__Host-session="));
    assert!(!json.contains("session="));
}

#[test]
fn contract_types_have_their_formats() {
    let schemas = &document()["components"]["schemas"];
    for (schema, field) in [
        ("Member", "joined_at"),
        ("Invitation", "created_at"),
        ("Invitation", "expires_at"),
        ("AuditEntry", "created_at"),
        ("Client", "archived_at"),
        ("Client", "created_at"),
        ("Client", "updated_at"),
        ("Document", "created_at"),
        ("Document", "updated_at"),
        ("DocumentSummary", "created_at"),
        ("DocumentSummary", "updated_at"),
        ("Document", "issued_at"),
        ("PasskeyView", "created_at"),
        ("PasskeyView", "last_used_at"),
    ] {
        assert_eq!(schemas[schema]["properties"][field]["format"], "date-time");
    }
    for schema in ["RegisterBody", "LoginBody"] {
        assert_eq!(
            schemas[schema]["properties"]["password"]["format"],
            "password"
        );
    }
    assert_eq!(
        schemas["AuditEntry"]["properties"]["input"],
        json!({ "type": "object" })
    );
    for (schema, field) in [
        ("CeremonyBody", "options"),
        ("CredentialBody", "credential"),
        ("NewPasskeyBody", "credential"),
    ] {
        assert_eq!(
            schemas[schema]["properties"][field],
            json!({ "type": "object" })
        );
    }
    for id in ["TenantId", "UserId"] {
        assert_eq!(schemas[id], json!({ "type": "string", "format": "uuid" }));
    }
    assert_eq!(
        schemas["ErrorDetail"]["required"],
        json!(["code", "message", "request_id"])
    );
}

fn app(env: &str) -> Router {
    let env = env.to_string();
    let settings =
        Settings::from_lookup(&move |name: &str| (name == "APP_ENV").then(|| env.clone())).unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    build_router(AppState::new(identity, settings, None))
}

async fn get(app: Router, uri: &str) -> (StatusCode, Option<String>, String) {
    let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .map(|value| value.to_str().unwrap().to_string());
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        content_type,
        String::from_utf8(bytes.to_vec()).unwrap(),
    )
}

#[tokio::test]
async fn development_serves_the_document() {
    for env in ["development", "test"] {
        let (status, content_type, body) = get(app(env), OPENAPI_PATH).await;
        assert_eq!(status, StatusCode::OK, "{env}");
        assert_eq!(content_type.as_deref(), Some("application/json"), "{env}");
        assert_eq!(body, openapi_json().unwrap(), "{env}");
    }
}

#[tokio::test]
async fn production_does_not_serve_the_document() {
    let (status, content_type, body) = get(app("production"), OPENAPI_PATH).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(content_type.as_deref(), Some("application/json"));
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["error"]["code"], "not_found");
    assert_eq!(body["error"]["message"], "Resource not found");
}

#[test]
fn line_input_has_the_kind_optional_and_tiers_properties() {
    let schemas = &document()["components"]["schemas"];
    let properties = &schemas["LineInput"]["properties"];
    let required = schemas["LineInput"]["required"].as_array().unwrap();
    for field in [
        "kind",
        "optional",
        "tiers",
        "details",
        "period",
        "tier_mode",
    ] {
        assert!(properties.get(field).is_some(), "LineInput.{field}");
        assert!(!required.contains(&json!(field)), "LineInput.{field}");
    }
    for field in ["details", "period", "tier_mode"] {
        let line = &schemas["DocumentLine"]["properties"][field];
        assert!(line.is_object(), "DocumentLine.{field}");
    }
    assert_eq!(schemas["TierMode"]["enum"], json!(["unit", "package"]));
    let convert = &schemas["ConvertBody"]["properties"];
    assert!(convert["quantities"].is_object());
    assert!(convert.get("packages").is_none());
    let choice = &schemas["QuantityChoice"]["properties"];
    assert!(choice["line_id"].is_object() && choice["quantity"].is_object());
    assert!(schemas.get("PackageChoice").is_none());
}

#[test]
fn numbering_enums_are_the_kinds_and_resets() {
    let schemas = &document()["components"]["schemas"];
    assert_eq!(
        schemas["Kind"],
        json!({ "type": "string", "enum": ["invoice", "quote", "credit_note"] })
    );
    assert_eq!(
        schemas["Reset"],
        json!({ "type": "string", "enum": ["yearly", "monthly", "never"] })
    );
    assert_eq!(
        schemas["SeriesView"]["properties"]["reset"],
        json!({ "$ref": "#/components/schemas/Reset" })
    );
}

#[test]
fn issued_documents_have_dates_and_named_snapshots() {
    let schemas = &document()["components"]["schemas"];
    for (schema, field) in [
        ("Document", "issue_date"),
        ("Document", "due_date"),
        ("Document", "valid_until"),
        ("DocumentSummary", "issue_date"),
    ] {
        assert_eq!(schemas[schema]["properties"][field]["format"], "date");
    }
    let properties = &schemas["Document"]["properties"];
    for (field, name) in [("seller", "SellerSnapshot"), ("buyer", "BuyerSnapshot")] {
        let reference = format!("#/components/schemas/{name}");
        assert!(
            properties[field].to_string().contains(&reference),
            "{field}"
        );
    }
    let seller = schemas["SellerSnapshot"]["properties"].as_object().unwrap();
    let fields: BTreeSet<&str> = seller.keys().map(String::as_str).collect();
    let expected = [
        "legal_name",
        "address",
        "vat_number",
        "coc_number",
        "iban",
        "bic",
        "email",
        "phone",
        "website",
    ];
    assert_eq!(fields, expected.into_iter().collect());
    let buyer = schemas["BuyerSnapshot"]["properties"].as_object().unwrap();
    let fields: BTreeSet<&str> = buyer.keys().map(String::as_str).collect();
    let expected = [
        "name",
        "kind",
        "address",
        "vat_number",
        "coc_number",
        "email",
    ];
    assert_eq!(fields, expected.into_iter().collect());
    assert!(schemas["DocumentSummary"]["properties"]["number"].is_object());
}

#[test]
fn the_import_batch_is_named_in_the_contract() {
    let schemas = &document()["components"]["schemas"];
    let batch = &schemas["ImportBatch"]["properties"];
    for (field, name) in [("clients", "ImportClient"), ("documents", "ImportDocument")] {
        let reference = format!("#/components/schemas/{name}");
        assert_eq!(batch[field]["items"]["$ref"], reference.as_str(), "{field}");
    }
    let sources = json!(["manual", "rompslomp", "rompslomp_xlsx"]);
    assert_eq!(
        schemas["ImportSource"],
        json!({ "type": "string", "enum": sources })
    );
    let xlsx = &document()["paths"]["/api/v1/imports/rompslomp-xlsx"]["post"]["requestBody"];
    let media = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
    let binary = json!({ "type": "string", "format": "binary" });
    assert_eq!(xlsx["content"][media]["schema"], binary);
    let pdf = &document()["paths"]["/api/v1/documents/{id}/pdf"]["get"]["responses"]["200"];
    assert_eq!(pdf["content"]["application/pdf"]["schema"], binary);
    let totals = &schemas["DocumentSourceTotals"]["description"];
    let authoritative =
        "Totals as issued by the source system; authoritative for imported documents";
    assert_eq!(totals, authoritative);
    let commit = &schemas["CommitImport"]["properties"]["batch"];
    assert_eq!(commit["$ref"], "#/components/schemas/ImportBatch");
}
