#![cfg(test)]

use std::net::IpAddr;

use auth::LoginPath;
use auth::throttle::take_slot;
use db::TestDb;
use kernel::AppError;
use oauth::clients::{MAX_CLIENT_NAME_CHARS, MAX_REDIRECT_URIS, ValidMetadata, validate};
use oauth::redirect::{
    LOOPBACK_HOSTS, RedirectUri, encode_component, parse_redirect, redirect_allowed, redirect_host,
    with_params,
};
use oauth::{Failure, OauthError, find_client, register};
use serde_json::{Value, json};

const CB: &str = "https://client.example.com/cb";
const IP: &str = "192.0.2.10";

fn error_of(metadata: Value) -> &'static str {
    validate(&metadata).unwrap_err().error
}

fn base() -> Value {
    json!({ "client_name": "Fictional Desktop", "redirect_uris": [CB] })
}

fn with(name: &str, value: Value) -> Value {
    let mut metadata = base();
    metadata[name] = value;
    metadata
}

#[test]
fn r4_minimal_metadata_gets_both_grant_types() {
    let valid = validate(&base()).unwrap();
    let expected = ValidMetadata {
        client_name: "Fictional Desktop".into(),
        redirect_uris: vec![CB.into()],
        grant_types: vec!["authorization_code", "refresh_token"],
    };
    assert_eq!(valid, expected);
    assert_eq!((MAX_CLIENT_NAME_CHARS, MAX_REDIRECT_URIS), (100, 10));
}

#[test]
fn r4_the_metadata_must_be_an_object() {
    for metadata in [json!([]), json!("x"), json!(null), json!(1)] {
        let error = validate(&metadata).unwrap_err();
        assert_eq!(error.error, "invalid_client_metadata", "{metadata}");
        assert_eq!(
            error.description,
            "The client metadata must be a JSON object"
        );
    }
}

#[test]
fn r4_the_client_name_is_one_to_a_hundred_characters() {
    let name = |value: Value| validate(&with("client_name", value)).map(|v| v.client_name);
    assert_eq!(name(json!(" Ann's agent ")).unwrap(), "Ann's agent");
    assert_eq!(name(json!("A")).unwrap(), "A");
    assert_eq!(name(json!("é".repeat(100))).unwrap(), "é".repeat(100));
    for value in [
        json!(""),
        json!("   "),
        json!("x".repeat(101)),
        json!(7),
        json!(null),
    ] {
        let error = name(value.clone()).unwrap_err();
        assert_eq!(error.error, "invalid_client_metadata", "{value}");
        assert_eq!(error.description, "client_name must be 1 to 100 characters");
    }
    let mut missing = base();
    missing.as_object_mut().unwrap().remove("client_name");
    assert_eq!(error_of(missing), "invalid_client_metadata");
}

#[test]
fn r4_redirect_uris_are_one_to_ten_valid_uris() {
    let uris = |value: Value| validate(&with("redirect_uris", value)).map(|v| v.redirect_uris);
    let ten: Vec<String> = (0..10).map(|i| format!("{CB}{i}")).collect();
    assert_eq!(uris(json!(ten)).unwrap(), ten);
    let doubled = json!([CB, "http://127.0.0.1/cb", CB]);
    assert_eq!(uris(doubled).unwrap(), [CB, "http://127.0.0.1/cb"]);
    let eleven: Vec<String> = (0..11).map(|i| format!("{CB}{i}")).collect();
    let refused = [
        json!([]),
        json!(eleven),
        json!(CB),
        json!([CB, 5]),
        json!([CB, "http://client.example.com/cb"]),
        json!(null),
    ];
    for value in refused {
        let error = uris(value.clone()).unwrap_err();
        assert_eq!(error.error, "invalid_redirect_uri", "{value}");
        let text = "redirect_uris must be 1 to 10 https or loopback http URIs without a fragment";
        assert_eq!(error.description, text);
    }
    let mut missing = base();
    missing.as_object_mut().unwrap().remove("redirect_uris");
    missing["client_name"] = json!("");
    assert_eq!(error_of(missing), "invalid_redirect_uri");
}

#[test]
fn r4_only_public_clients_are_registered() {
    let method = |value: Value| validate(&with("token_endpoint_auth_method", value));
    assert!(method(json!("none")).is_ok());
    for value in [
        json!("client_secret_basic"),
        json!("client_secret_post"),
        json!(null),
    ] {
        let error = method(value.clone()).unwrap_err();
        let expected = OauthError::new(
            "invalid_client_metadata",
            "token_endpoint_auth_method must be none",
        );
        assert_eq!(error, expected, "{value}");
    }
}

#[test]
fn r4_grant_types_are_a_subset_of_the_supported_two() {
    let types = |value: Value| validate(&with("grant_types", value)).map(|v| v.grant_types);
    assert_eq!(
        types(json!(["authorization_code"])).unwrap(),
        ["authorization_code"]
    );
    assert_eq!(types(json!(["refresh_token"])).unwrap(), ["refresh_token"]);
    let both = json!(["refresh_token", "authorization_code", "refresh_token"]);
    assert_eq!(
        types(both).unwrap(),
        ["authorization_code", "refresh_token"]
    );
    let refused = [
        json!([]),
        json!(["implicit"]),
        json!(["authorization_code", "client_credentials"]),
        json!("authorization_code"),
        json!([1]),
    ];
    for value in refused {
        let error = types(value.clone()).unwrap_err();
        assert_eq!(error.error, "invalid_client_metadata", "{value}");
        let text = "grant_types must be a non-empty subset of authorization_code and refresh_token";
        assert_eq!(error.description, text);
    }
}

#[test]
fn r4_response_types_must_be_code() {
    let types = |value: Value| validate(&with("response_types", value));
    assert!(types(json!(["code"])).is_ok());
    for value in [
        json!(["token"]),
        json!(["code", "token"]),
        json!([]),
        json!("code"),
    ] {
        let error = types(value.clone()).unwrap_err();
        let expected = OauthError::new(
            "invalid_client_metadata",
            "response_types must be [\"code\"]",
        );
        assert_eq!(error, expected, "{value}");
    }
}

#[test]
fn r4_redirect_uris_are_https_or_loopback_http() {
    let accepted = [
        (CB, false, "client.example.com", None, "/cb"),
        (
            "https://client.example.com:8443/cb?x=1",
            false,
            "client.example.com",
            Some(8443),
            "/cb?x=1",
        ),
        (
            "https://client.example.com",
            false,
            "client.example.com",
            None,
            "",
        ),
        (
            "https://client.example.com?x=1",
            false,
            "client.example.com",
            None,
            "?x=1",
        ),
        ("https://192.0.2.1/cb", false, "192.0.2.1", None, "/cb"),
        ("http://127.0.0.1/cb", true, "127.0.0.1", None, "/cb"),
        (
            "http://127.0.0.1:53682/cb",
            true,
            "127.0.0.1",
            Some(53682),
            "/cb",
        ),
        ("http://[::1]:8080/cb", true, "[::1]", Some(8080), "/cb"),
        ("http://[::1]", true, "[::1]", None, ""),
        (
            "http://localhost:65535/callback",
            true,
            "localhost",
            Some(65535),
            "/callback",
        ),
    ];
    for (uri, loopback, host, port, tail) in accepted {
        let expected = RedirectUri {
            loopback,
            host: host.into(),
            port,
            tail: tail.into(),
        };
        assert_eq!(parse_redirect(uri), Some(expected), "{uri}");
    }
    assert_eq!(LOOPBACK_HOSTS, ["127.0.0.1", "[::1]", "localhost"]);
}

#[test]
fn r4_wildcards_userinfo_fragments_and_other_hosts_are_refused() {
    let refused = [
        "http://client.example.com/cb",
        "http://127.0.0.2/cb",
        "http://localhost.example.com/cb",
        "http://[::2]/cb",
        "https:///cb",
        "https://user@client.example.com/cb",
        "https://user:pw@client.example.com/cb",
        "http://user@127.0.0.1/cb",
        "https://client.example.com/cb#frag",
        "https://client.example.com/cb#",
        "http://127.0.0.1/cb#x",
        "https://*.example.com/cb",
        "https://client.example.com/*",
        "ftp://client.example.com/cb",
        "client.example.com/cb",
        "HTTPS://client.example.com/cb",
        "https://client.example.com:/cb",
        "https://client.example.com:0/cb",
        "https://client.example.com:65536/cb",
        "https://client.example.com:8a/cb",
        "https://client.example.com:+8/cb",
        "https://client .example.com/cb",
        "https://client..example.com/cb",
        "https://.example.com/cb",
        "https://client.example.com./cb",
        "https://client_x.example.com/cb",
        "https://[::1]/cb",
        "http://[::1/cb",
        "http://[::1]x/cb",
        "https://client.example.com/c\\b",
        "https://client.example.com/cb\n",
        "https://client.example.com/c b",
        "",
    ];
    for uri in refused {
        assert_eq!(parse_redirect(uri), None, "{uri}");
    }
}

#[test]
fn r4_r5_registered_uris_match_exactly_except_the_loopback_port() {
    let registered = [
        CB.to_string(),
        "http://127.0.0.1/cb".to_string(),
        "http://localhost:4000/done".to_string(),
    ];
    for uri in [
        CB,
        "http://127.0.0.1/cb",
        "http://127.0.0.1:61000/cb",
        "http://localhost/done",
        "http://localhost:4001/done",
    ] {
        assert!(redirect_allowed(&registered, uri), "{uri}");
    }
    for uri in [
        "https://client.example.com:443/cb",
        "https://client.example.com/cb/",
        "https://client.example.com/CB",
        "https://other.example.com/cb",
        "http://127.0.0.1:61000/cb2",
        "http://127.0.0.1:61000/cb?x=1",
        "http://[::1]:61000/cb",
        "http://localhost:4000/cb",
        "https://client.example.com/cb#x",
        "",
    ] {
        assert!(!redirect_allowed(&registered, uri), "{uri}");
    }
    let odd = ["https://client.example.com/cb#x".to_string()];
    assert!(!redirect_allowed(&odd, "https://client.example.com/cb#x"));
    let https = ["https://client.example.com:8443/cb".to_string()];
    assert!(!redirect_allowed(
        &https,
        "https://client.example.com:9443/cb"
    ));
}

#[test]
fn r5_redirect_parameters_are_percent_encoded() {
    assert_eq!(encode_component("aZ09-._~"), "aZ09-._~");
    assert_eq!(
        encode_component("a b&c=d/é?#+"),
        "a%20b%26c%3Dd%2F%C3%A9%3F%23%2B"
    );
    let params = [("code", "x y"), ("iss", "https://app.example.com")];
    assert_eq!(
        with_params(CB, &params),
        "https://client.example.com/cb?code=x%20y&iss=https%3A%2F%2Fapp.example.com"
    );
    assert_eq!(
        with_params("https://client.example.com/cb?tenant=1", &params[..1]),
        "https://client.example.com/cb?tenant=1&code=x%20y"
    );
    assert_eq!(redirect_host(CB), Some("client.example.com".into()));
    assert_eq!(redirect_host("http://[::1]:9/cb"), Some("[::1]".into()));
    assert_eq!(redirect_host("http://client.example.com/cb"), None);
}

#[tokio::test]
async fn r4_registration_stores_a_public_client() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ip: IpAddr = IP.parse().unwrap();
    let metadata = json!({
        "client_name": " Fictional Desktop ",
        "redirect_uris": [CB, "http://127.0.0.1/cb"],
        "token_endpoint_auth_method": "none",
        "grant_types": ["authorization_code"],
        "response_types": ["code"],
        "software_id": "ignored",
    });
    let client = register(db, &metadata, ip).await.unwrap();
    assert_eq!(client.client_id.len(), 43);
    assert!(
        client
            .client_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    );
    let now: i64 = sqlx::query_scalar("SELECT extract(epoch FROM now())::bigint")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert!(
        (now - 5..=now + 1).contains(&client.client_id_issued_at),
        "{}",
        client.client_id_issued_at
    );
    let body = serde_json::to_value(&client).unwrap();
    let expected = json!({
        "client_id": client.client_id,
        "client_id_issued_at": client.client_id_issued_at,
        "client_name": "Fictional Desktop",
        "redirect_uris": [CB, "http://127.0.0.1/cb"],
        "grant_types": ["authorization_code"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    assert_eq!(body, expected);
    let found = find_client(db, &client.client_id).await.unwrap().unwrap();
    assert_eq!(found.client_id, client.client_id);
    assert_eq!(found.client_name, "Fictional Desktop");
    assert_eq!(found.redirect_uris, [CB, "http://127.0.0.1/cb"]);
    let sql = "SELECT host(created_ip) FROM oauth_clients WHERE client_id = $1";
    let stored_ip: String = sqlx::query_scalar(sql)
        .bind(&client.client_id)
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(stored_ip, IP);
    let other = register(db, &base(), ip).await.unwrap();
    assert_ne!(other.client_id, client.client_id);
    assert_eq!(find_client(db, "unknown-client").await.unwrap(), None);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_invalid_metadata_registers_nothing() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ip: IpAddr = IP.parse().unwrap();
    let bad = with("redirect_uris", json!(["http://client.example.com/cb"]));
    match register(db, &bad, ip).await {
        Err(Failure::Oauth(error)) => assert_eq!(error.error, "invalid_redirect_uri"),
        other => panic!("expected Err(Failure::Oauth), got {other:?}"),
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM oauth_clients")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(count, 0);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_twenty_registrations_per_ip_per_hour() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ip: IpAddr = IP.parse().unwrap();
    for _ in 0..20 {
        take_slot(db, LoginPath::OauthRegister(ip)).await.unwrap();
    }
    let limited = take_slot(db, LoginPath::OauthRegister(ip)).await;
    assert_eq!(limited, Err(AppError::RateLimited));
    let other: IpAddr = "192.0.2.11".parse().unwrap();
    take_slot(db, LoginPath::OauthRegister(other))
        .await
        .unwrap();
    take_slot(db, LoginPath::OauthToken(ip)).await.unwrap();
    sqlx::query(
        "UPDATE login_attempts SET attempted_at = now() - interval '59 minutes' \
         WHERE scope = 'oauth_register'",
    )
    .execute(db.pool())
    .await
    .unwrap();
    let still = take_slot(db, LoginPath::OauthRegister(ip)).await;
    assert_eq!(still, Err(AppError::RateLimited));
    sqlx::query(
        "UPDATE login_attempts SET attempted_at = now() - interval '61 minutes' \
         WHERE scope = 'oauth_register'",
    )
    .execute(db.pool())
    .await
    .unwrap();
    take_slot(db, LoginPath::OauthRegister(ip)).await.unwrap();
    let sql = "SELECT scope, count(*) FROM login_attempts GROUP BY scope ORDER BY scope";
    let rows: Vec<(String, i64)> = sqlx::query_as(sql).fetch_all(db.pool()).await.unwrap();
    let expected = [
        ("oauth_register".to_string(), 1),
        ("oauth_token".to_string(), 1),
    ];
    assert_eq!(rows, expected);
    test.drop_db().await.unwrap();
}
