#![cfg(test)]

use std::net::IpAddr;

use auth::codes::{CEREMONY_INVALID, PASSKEY_EXISTS, PASSKEY_INVALID, PASSKEY_LIMIT};
use auth::testing::{TEST_ORIGIN, TestPasskey};
use auth::{
    EventContext, MAX_PASSKEYS, NewPasskey, PasskeyView, PasswordPolicy, SignupInput, Token,
    finish_registration, list_passkeys, remove_passkey, rename_passkey, signup, start_registration,
};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use config::WebauthnSettings;
use db::{Db, TestDb};
use kernel::{AppError, FieldError, UserId};
use serde_json::{Value, json};
use uuid::Uuid;

const EVIL: &str = "https://evil.example.net";

fn soft() -> TestPasskey {
    TestPasskey::new().unwrap()
}

fn settings() -> WebauthnSettings {
    WebauthnSettings::parse(TEST_ORIGIN, None, "Ledger Lane").unwrap()
}

fn ctx() -> EventContext {
    EventContext::new(
        "203.0.113.60".parse::<IpAddr>().unwrap(),
        Some("Laptop/2.0"),
        false,
    )
}

async fn person(db: &Db, email: &str) -> UserId {
    let input = SignupInput {
        email: email.into(),
        password: "correct horse battery".into(),
        display_name: "Ann Fictional".into(),
        organization_name: "Fictional Works".into(),
    };
    signup(db, &PasswordPolicy::default(), None, input, &ctx())
        .await
        .unwrap()
        .signed_in()
        .unwrap()
        .user_id
}

async fn finish(
    db: &Db,
    user: UserId,
    ceremony: &Token,
    credential: &Value,
    name: &str,
) -> Result<PasskeyView, AppError> {
    let input = NewPasskey {
        ceremony,
        credential,
        name,
    };
    finish_registration(db, Some(&settings()), user, input, &ctx()).await
}

async fn register(db: &Db, key: &mut TestPasskey, user: UserId, name: &str) -> PasskeyView {
    let (ceremony, options) = begin(db, user).await;
    let credential = key.register(&options).unwrap();
    finish(db, user, &ceremony, &credential, name)
        .await
        .unwrap()
}

async fn begin(db: &Db, user: UserId) -> (Token, Value) {
    let (ceremony, options) = start_registration(db, Some(&settings()), user)
        .await
        .unwrap();
    (ceremony, serde_json::to_value(options).unwrap())
}

async fn kinds(db: &Db) -> Vec<String> {
    sqlx::query_scalar("SELECT kind FROM auth_events WHERE kind LIKE 'passkey%' ORDER BY id")
        .fetch_all(db.pool())
        .await
        .unwrap()
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

fn ceremony_invalid() -> AppError {
    AppError::BadRequest {
        code: CEREMONY_INVALID,
        message: "The passkey request has expired or was already used".into(),
    }
}

fn passkey_invalid() -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: "credential".into(),
            code: PASSKEY_INVALID,
            detail: None,
            message: "The passkey could not be verified".into(),
        }],
    }
}

fn raw_id(credential: &Value) -> Vec<u8> {
    URL_SAFE_NO_PAD
        .decode(credential["rawId"].as_str().unwrap())
        .unwrap()
}

#[tokio::test]
async fn r4_registration_asks_for_a_verified_resident_key_and_stores_it() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let mut key = soft();
    let (ceremony, options) = begin(db, ann).await;
    assert_eq!(
        options["publicKey"]["rp"],
        json!({ "id": "app.example.com", "name": "Ledger Lane" })
    );
    let selection = &options["publicKey"]["authenticatorSelection"];
    assert_eq!(selection["residentKey"], "required");
    assert_eq!(selection["requireResidentKey"], true);
    assert_eq!(selection["userVerification"], "required");
    assert_eq!(options["publicKey"]["user"]["name"], "ann@example.com");
    assert_eq!(options["publicKey"]["user"]["displayName"], "Ann Fictional");
    let handle = URL_SAFE_NO_PAD.encode(ann.as_uuid().as_bytes());
    assert_eq!(options["publicKey"]["user"]["id"], json!(handle));
    assert_eq!(options["publicKey"]["excludeCredentials"], json!([]));
    let stored: (Option<Uuid>, String, bool) = sqlx::query_as(
        "SELECT user_id, kind, expires_at BETWEEN now() + interval '299 seconds' \
         AND now() + interval '301 seconds' FROM webauthn_ceremonies WHERE token_hash = $1",
    )
    .bind(ceremony.hash().as_slice())
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(stored, (Some(ann.as_uuid()), "register".into(), true));
    let credential = key.register(&options).unwrap();
    let view = finish(db, ann, &ceremony, &credential, "  MacBook ")
        .await
        .unwrap();
    assert_eq!(view.name, "MacBook");
    assert_eq!(view.last_used_at, None);
    assert_eq!(view.created_at.len(), 27);
    assert!(view.created_at.ends_with('Z'));
    let row: (Uuid, Vec<u8>, bool) = sqlx::query_as(
        "SELECT user_id, credential_id, passkey #> '{cred,user_verified}' = 'true' \
         FROM passkeys WHERE id = $1",
    )
    .bind(view.id)
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(row, (ann.as_uuid(), raw_id(&credential), true));
    assert_eq!(kinds(db).await, ["passkey_registered"]);
    let user: Option<Uuid> =
        sqlx::query_scalar("SELECT user_id FROM auth_events WHERE kind = 'passkey_registered'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(user, Some(ann.as_uuid()));
    let (_, again) = begin(db, ann).await;
    let excluded = &again["publicKey"]["excludeCredentials"];
    assert_eq!(excluded.as_array().unwrap().len(), 1);
    assert_eq!(excluded[0]["id"], credential["rawId"]);
    assert_eq!(excluded[0]["type"], "public-key");
    assert_eq!(
        finish(db, ann, &ceremony, &credential, "MacBook").await,
        Err(ceremony_invalid())
    );
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_passkeys_are_listed_renamed_and_removed_by_their_owner_only() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    let mut key = soft();
    let first = register(db, &mut key, ann, "MacBook").await;
    let second = register(db, &mut key, ann, "Phone").await;
    assert_eq!(
        list_passkeys(db, ann).await.unwrap(),
        [first.clone(), second.clone()]
    );
    assert_eq!(list_passkeys(db, bob).await.unwrap(), []);
    let renamed = rename_passkey(db, ann, first.id, " Work laptop ", &ctx())
        .await
        .unwrap();
    assert_eq!(
        renamed,
        PasskeyView {
            name: "Work laptop".into(),
            ..first.clone()
        }
    );
    let too_long = "a".repeat(61);
    let error = rename_passkey(db, ann, first.id, &too_long, &ctx())
        .await
        .unwrap_err();
    assert_eq!(error.status_code(), 422);
    assert_eq!(
        rename_passkey(db, bob, first.id, "Mine", &ctx()).await,
        Err(AppError::NotFound)
    );
    assert_eq!(
        remove_passkey(db, bob, first.id, &ctx()).await,
        Err(AppError::NotFound)
    );
    remove_passkey(db, ann, first.id, &ctx()).await.unwrap();
    assert_eq!(
        remove_passkey(db, ann, first.id, &ctx()).await,
        Err(AppError::NotFound)
    );
    assert_eq!(list_passkeys(db, ann).await.unwrap(), [second]);
    assert_eq!(
        kinds(db).await,
        [
            "passkey_registered",
            "passkey_registered",
            "passkey_renamed",
            "passkey_removed"
        ]
    );
    let owners: Vec<Option<Uuid>> =
        sqlx::query_scalar("SELECT user_id FROM auth_events WHERE kind LIKE 'passkey%'")
            .fetch_all(db.pool())
            .await
            .unwrap();
    assert!(owners.iter().all(|owner| *owner == Some(ann.as_uuid())));
    test.drop_db().await.unwrap();
}

async fn fill(db: &Db, user: UserId, total: i64) {
    for n in 0..total {
        sqlx::query(
            "INSERT INTO passkeys (user_id, credential_id, passkey, name) \
             VALUES ($1, $2, '{}', $3)",
        )
        .bind(user.as_uuid())
        .bind(Uuid::new_v4().as_bytes().as_slice())
        .bind(format!("Key {n}"))
        .execute(db.pool())
        .await
        .unwrap();
    }
}

fn limit() -> AppError {
    AppError::Conflict {
        code: PASSKEY_LIMIT,
        message: "The maximum number of passkeys is reached".into(),
    }
}

#[tokio::test]
async fn r4_a_user_has_at_most_twenty_passkeys() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    assert_eq!(MAX_PASSKEYS, 20);
    let ann = person(db, "ann@example.com").await;
    let mut key = soft();
    fill(db, ann, 19).await;
    let (ceremony, options) = begin(db, ann).await;
    assert_eq!(
        options["publicKey"]["excludeCredentials"]
            .as_array()
            .unwrap()
            .len(),
        19
    );
    let credential = key.register(&options).unwrap();
    fill(db, ann, 1).await;
    let result = finish(db, ann, &ceremony, &credential, "Phone").await;
    assert_eq!(result, Err(limit()));
    assert_eq!(count(db, "SELECT count(*) FROM passkeys").await, 20);
    assert_eq!(
        count(db, "SELECT count(*) FROM webauthn_ceremonies").await,
        0
    );
    let refused = start_registration(db, Some(&settings()), ann).await;
    assert_eq!(refused.map(|_| ()), Err(limit()));
    let bob = person(db, "bob@example.com").await;
    fill(db, bob, 19).await;
    register(db, &mut key, bob, "Twentieth").await;
    assert_eq!(list_passkeys(db, bob).await.unwrap().len(), 20);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_a_credential_that_is_already_registered_is_a_conflict() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    let mut key = soft();
    let (ceremony, options) = begin(db, ann).await;
    let credential = key.register(&options).unwrap();
    sqlx::query(
        "INSERT INTO passkeys (user_id, credential_id, passkey, name) \
         VALUES ($1, $2, '{}', 'Other')",
    )
    .bind(bob.as_uuid())
    .bind(raw_id(&credential))
    .execute(db.pool())
    .await
    .unwrap();
    let exists = AppError::Conflict {
        code: PASSKEY_EXISTS,
        message: "This passkey is already registered".into(),
    };
    assert_eq!(
        finish(db, ann, &ceremony, &credential, "Phone").await,
        Err(exists)
    );
    assert_eq!(list_passkeys(db, ann).await.unwrap(), []);
    assert_eq!(
        count(db, "SELECT count(*) FROM webauthn_ceremonies").await,
        0
    );
    assert_eq!(kinds(db).await, Vec::<String>::new());
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_another_users_or_an_expired_ceremony_is_invalid() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    let mut key = soft();
    let (ceremony, options) = begin(db, ann).await;
    let credential = key.register(&options).unwrap();
    let stolen = finish(db, bob, &ceremony, &credential, "Phone").await;
    assert_eq!(stolen, Err(ceremony_invalid()));
    assert_eq!(list_passkeys(db, bob).await.unwrap(), []);
    finish(db, ann, &ceremony, &credential, "Phone")
        .await
        .unwrap();
    let (ceremony, options) = begin(db, ann).await;
    let credential = key.register(&options).unwrap();
    sqlx::query("UPDATE webauthn_ceremonies SET expires_at = now() - interval '1 second'")
        .execute(db.pool())
        .await
        .unwrap();
    let expired = finish(db, ann, &ceremony, &credential, "Tablet").await;
    assert_eq!(expired, Err(ceremony_invalid()));
    assert_eq!(
        count(db, "SELECT count(*) FROM webauthn_ceremonies").await,
        1
    );
    let unknown = finish(db, ann, &Token::generate(), &credential, "Tablet").await;
    assert_eq!(unknown, Err(ceremony_invalid()));
    assert_eq!(list_passkeys(db, ann).await.unwrap().len(), 1);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_a_bad_name_is_rejected_before_the_ceremony_is_used() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let mut key = soft();
    let (ceremony, options) = begin(db, ann).await;
    let credential = key.register(&options).unwrap();
    let error = finish(db, ann, &ceremony, &credential, "  ")
        .await
        .unwrap_err();
    assert_eq!(error.status_code(), 422);
    finish(db, ann, &ceremony, &credential, "Phone")
        .await
        .unwrap();
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_a_credential_for_another_origin_is_refused() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let mut key = TestPasskey::at(EVIL).unwrap();
    let (ceremony, options) = begin(db, ann).await;
    let credential = key.register(&options).unwrap();
    assert_eq!(
        finish(db, ann, &ceremony, &credential, "Phone").await,
        Err(passkey_invalid())
    );
    assert_eq!(
        finish(db, ann, &ceremony, &credential, "Phone").await,
        Err(ceremony_invalid())
    );
    let (ceremony, options) = begin(db, ann).await;
    key.use_origin(TEST_ORIGIN).unwrap();
    let credential = key.register(&options).unwrap();
    finish(db, ann, &ceremony, &credential, "Phone")
        .await
        .unwrap();
    let (ceremony, _) = begin(db, ann).await;
    let garbage = json!({ "id": "x" });
    assert_eq!(
        finish(db, ann, &ceremony, &garbage, "Phone").await,
        Err(passkey_invalid())
    );
    assert_eq!(list_passkeys(db, ann).await.unwrap().len(), 1);
    test.drop_db().await.unwrap();
}
