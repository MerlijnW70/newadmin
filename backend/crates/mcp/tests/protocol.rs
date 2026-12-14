#![cfg(test)]

use agents::{AgentPrincipal, AgentScope};
use db::TestDb;
use kernel::{MembershipRole, TenantId, UserId};
use mcp::jsonrpc::{
    INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, Message, Notification, PARSE_ERROR,
    Rejection, Request, RpcError, failure, is_id, parse, success,
};
use mcp::protocol::{
    DEFAULT_VERSION, INSTRUCTIONS, SERVER_VERSION, SUPPORTED_VERSIONS, VERSION_HEADER,
    header_version, initialize, negotiate, ping, supported,
};
use mcp::{INITIALIZE, PING, Session, TOOLS_CALL, TOOLS_LIST, answer, respond};
use serde_json::{Value, json};
use sqlx::types::Uuid;

const NAME: &str = "Ledger Lane";

fn rejected(body: &str) -> Rejection {
    parse(body.as_bytes()).unwrap_err()
}

fn request(body: Value) -> Request {
    match parse(body.to_string().as_bytes()).unwrap() {
        Message::Request(request) => request,
        other => panic!("expected Message::Request, got {other:?}"),
    }
}

fn principal() -> AgentPrincipal {
    AgentPrincipal {
        grant_id: Uuid::from_u128(1),
        tenant: TenantId::from_uuid(Uuid::from_u128(2)),
        user: UserId::from_uuid(Uuid::from_u128(3)),
        role: MembershipRole::Owner,
        scopes: vec![AgentScope::Read],
        allowlist: Some(vec!["clients.get".into()]),
        name: "Fictional helper".into(),
        expires_at: "2026-01-02T03:04:05.000006Z".into(),
    }
}

#[test]
fn r1_the_error_codes_are_the_json_rpc_ones() {
    assert_eq!(
        [
            PARSE_ERROR,
            INVALID_REQUEST,
            METHOD_NOT_FOUND,
            INVALID_PARAMS
        ],
        [-32700, -32600, -32601, -32602]
    );
    let errors = [
        (
            RpcError::PARSE,
            json!({ "code": -32700, "message": "Parse error" }),
        ),
        (
            RpcError::INVALID_REQUEST,
            json!({ "code": -32600, "message": "Invalid Request" }),
        ),
        (
            RpcError::METHOD_NOT_FOUND,
            json!({ "code": -32601, "message": "Method not found" }),
        ),
        (
            RpcError::INVALID_PARAMS,
            json!({ "code": -32602, "message": "Invalid params" }),
        ),
    ];
    for (error, expected) in errors {
        assert_eq!(error.to_json(), expected);
    }
}

#[test]
fn r1_invalid_json_is_a_parse_error_without_an_id() {
    for body in ["", "{", "not json", "{\"jsonrpc\": \"2.0\",}", "\u{7f}"] {
        let rejection = rejected(body);
        assert_eq!(
            rejection,
            Rejection {
                id: Value::Null,
                error: RpcError::PARSE
            },
            "{body}"
        );
        let expected = json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": { "code": -32700, "message": "Parse error" },
        });
        assert_eq!(rejection.to_json(), expected);
    }
}

#[test]
fn r1_batches_and_other_non_objects_are_invalid_requests() {
    let batch = json!([{ "jsonrpc": "2.0", "id": 1, "method": "ping" }]).to_string();
    for body in [batch.as_str(), "[]", "1", "\"ping\"", "null", "true"] {
        let rejection = rejected(body);
        assert_eq!(rejection.error, RpcError::INVALID_REQUEST, "{body}");
        assert_eq!(rejection.id, Value::Null, "{body}");
    }
}

#[test]
fn r1_malformed_requests_are_invalid_and_echo_a_valid_id() {
    let cases = [
        (json!({ "id": 7, "method": "ping" }), json!(7)),
        (
            json!({ "jsonrpc": "1.0", "id": "a", "method": "ping" }),
            json!("a"),
        ),
        (
            json!({ "jsonrpc": 2.0, "id": 7, "method": "ping" }),
            json!(7),
        ),
        (json!({ "jsonrpc": "2.0", "id": 7 }), json!(7)),
        (json!({ "jsonrpc": "2.0", "id": 7, "method": 5 }), json!(7)),
        (
            json!({ "jsonrpc": "2.0", "id": null, "method": "ping" }),
            Value::Null,
        ),
        (
            json!({ "jsonrpc": "2.0", "id": 1.5, "method": "ping" }),
            Value::Null,
        ),
        (
            json!({ "jsonrpc": "2.0", "id": true, "method": "ping" }),
            Value::Null,
        ),
        (
            json!({ "jsonrpc": "2.0", "id": [1], "method": "ping" }),
            Value::Null,
        ),
        (
            json!({ "jsonrpc": "2.0", "id": { "a": 1 }, "method": "ping" }),
            Value::Null,
        ),
        (json!({ "jsonrpc": "2.0", "method": null }), Value::Null),
    ];
    for (body, id) in cases {
        let rejection = rejected(&body.to_string());
        let expected = Rejection {
            id,
            error: RpcError::INVALID_REQUEST,
        };
        assert_eq!(rejection, expected, "{body}");
    }
}

#[test]
fn r1_requests_and_notifications_parse() {
    let parsed = request(json!({ "jsonrpc": "2.0", "id": 7, "method": "ping" }));
    let expected = Request {
        id: json!(7),
        method: "ping".into(),
        params: None,
    };
    assert_eq!(parsed, expected);
    let body = json!({ "jsonrpc": "2.0", "id": "abc", "method": "tools/list", "params": {} });
    let parsed = request(body);
    assert_eq!(parsed.id, json!("abc"));
    assert_eq!(parsed.params, Some(json!({})));
    for id in [
        json!(-3),
        json!(0),
        json!(u64::MAX),
        json!(i64::MIN),
        json!(""),
    ] {
        let body = json!({ "jsonrpc": "2.0", "id": id, "method": "ping" });
        assert_eq!(request(body).id, id);
    }
    let body = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let parsed = parse(body.to_string().as_bytes()).unwrap();
    let expected = Notification {
        method: "notifications/initialized".into(),
        params: None,
    };
    assert_eq!(parsed, Message::Notification(expected));
    assert_eq!(parsed.method(), "notifications/initialized");
    let with_params = json!({ "jsonrpc": "2.0", "method": "x", "params": [1] });
    let Message::Notification(note) = parse(with_params.to_string().as_bytes()).unwrap() else {
        panic!("a message without an id is a notification");
    };
    assert_eq!(note.params, Some(json!([1])));
    assert_eq!(
        request(json!({ "jsonrpc": "2.0", "id": 1, "method": "m" })).method,
        "m"
    );
}

#[test]
fn r1_ids_are_strings_or_integers() {
    for id in [json!("x"), json!(1), json!(-1), json!(u64::MAX)] {
        assert!(is_id(&id), "{id}");
    }
    for id in [json!(null), json!(1.5), json!(true), json!([]), json!({})] {
        assert!(!is_id(&id), "{id}");
    }
}

#[test]
fn r1_responses_echo_the_request_id() {
    let ok = success(&json!("req-1"), json!({ "a": 1 }));
    assert_eq!(
        ok,
        json!({ "jsonrpc": "2.0", "id": "req-1", "result": { "a": 1 } })
    );
    let error = failure(&json!(9), RpcError::METHOD_NOT_FOUND);
    let expected = json!({
        "jsonrpc": "2.0",
        "id": 9,
        "error": { "code": -32601, "message": "Method not found" },
    });
    assert_eq!(error, expected);
}

#[test]
fn r2_versions_are_negotiated_newest_first() {
    assert_eq!(
        SUPPORTED_VERSIONS,
        ["2025-11-25", "2025-06-18", "2025-03-26"]
    );
    for version in SUPPORTED_VERSIONS {
        assert_eq!(supported(version), Some(version));
        assert_eq!(negotiate(version), version);
    }
    for version in ["2024-11-05", "2099-01-01", "", "2025-11-25 "] {
        assert_eq!(supported(version), None, "{version}");
        assert_eq!(negotiate(version), "2025-11-25", "{version}");
    }
}

#[test]
fn r2_initialize_answers_capabilities_server_info_and_instructions() {
    let params = json!({ "protocolVersion": "2025-06-18", "capabilities": {} });
    let result = initialize(Some(&params), NAME).unwrap();
    let expected = json!({
        "protocolVersion": "2025-06-18",
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": NAME, "version": env!("CARGO_PKG_VERSION") },
        "instructions": INSTRUCTIONS,
    });
    assert_eq!(result, expected);
    assert_eq!(SERVER_VERSION, env!("CARGO_PKG_VERSION"));
    assert!(INSTRUCTIONS.contains("proposal"));
    assert!(INSTRUCTIONS.contains("approve"));
    let old = json!({ "protocolVersion": "2024-11-05" });
    let result = initialize(Some(&old), NAME).unwrap();
    assert_eq!(result["protocolVersion"], "2025-11-25");
}

#[test]
fn r2_initialize_without_a_version_string_has_invalid_params() {
    let cases = [
        None,
        Some(json!({})),
        Some(json!({ "protocolVersion": 20250618 })),
    ];
    for params in cases {
        let found = initialize(params.as_ref(), NAME);
        assert_eq!(found, Err(RpcError::INVALID_PARAMS), "{params:?}");
    }
}

#[test]
fn r2_the_version_header_defaults_and_must_be_supported() {
    assert_eq!(VERSION_HEADER, "mcp-protocol-version");
    assert_eq!(DEFAULT_VERSION, "2025-03-26");
    assert_eq!(header_version(None), Some("2025-03-26"));
    for version in SUPPORTED_VERSIONS {
        assert_eq!(header_version(Some(version)), Some(version));
    }
    assert_eq!(header_version(Some("2024-11-05")), None);
    assert_eq!(header_version(Some("")), None);
}

#[test]
fn r2_ping_is_an_empty_object() {
    assert_eq!(ping(), json!({}));
}

#[tokio::test]
async fn r1_r2_requests_are_answered_and_notifications_are_not() {
    let test_db = TestDb::create().await.unwrap();
    let agent = principal();
    let session = Session {
        db: test_db.db(),
        principal: &agent,
        server_name: NAME,
    };
    assert_eq!(
        (INITIALIZE, PING, TOOLS_LIST, TOOLS_CALL),
        ("initialize", "ping", "tools/list", "tools/call")
    );
    let ask = |id: Value, method: &str, params: Value| {
        request(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
    };
    let pinged = answer(&session, &ask(json!(1), "ping", json!({}))).await;
    assert_eq!(pinged, json!({ "jsonrpc": "2.0", "id": 1, "result": {} }));
    let init = ask(
        json!("i"),
        "initialize",
        json!({ "protocolVersion": "2025-03-26" }),
    );
    let initialized = answer(&session, &init).await;
    assert_eq!(initialized["id"], "i");
    assert_eq!(initialized["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(initialized["result"]["serverInfo"]["name"], NAME);
    let bad_init = answer(&session, &ask(json!(2), "initialize", json!({}))).await;
    assert_eq!(bad_init, failure(&json!(2), RpcError::INVALID_PARAMS));
    let listed = answer(&session, &ask(json!(3), "tools/list", json!({}))).await;
    assert_eq!(listed["result"]["tools"][0]["name"], "clients.get");
    assert_eq!(listed["result"]["tools"].as_array().unwrap().len(), 1);
    let unknown = answer(&session, &ask(json!(4), "resources/list", json!({}))).await;
    assert_eq!(unknown, failure(&json!(4), RpcError::METHOD_NOT_FOUND));
    let bad_call = answer(&session, &ask(json!(5), "tools/call", json!([]))).await;
    assert_eq!(bad_call, failure(&json!(5), RpcError::INVALID_PARAMS));
    let message = Message::Request(ask(json!(6), "ping", json!({})));
    let reply = respond(&session, &message).await;
    assert_eq!(
        reply,
        Some(json!({ "jsonrpc": "2.0", "id": 6, "result": {} }))
    );
    for method in [
        "notifications/initialized",
        "notifications/cancelled",
        "ping",
        "tools/call",
    ] {
        let note = Message::Notification(Notification {
            method: method.into(),
            params: None,
        });
        assert_eq!(respond(&session, &note).await, None, "{method}");
    }
    test_db.drop_db().await.unwrap();
}
