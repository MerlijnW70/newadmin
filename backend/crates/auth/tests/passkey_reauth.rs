#![cfg(test)]

use std::net::IpAddr;

use auth::codes::CEREMONY_INVALID;
use auth::testing::{TEST_ORIGIN, TestPasskey};
use auth::throttle::reauth_key;
use auth::{
    EventContext, LoginInput, LoginOutcome, NewPasskey, PasskeyReauth, PasswordPolicy, SessionInfo,
    SignupInput, Token, finish_reauth, finish_registration, login, resolve_session, signup,
    start_reauth, start_registration,
};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use config::WebauthnSettings;
use db::{Db, TestDb};
use kernel::{AppError, UserId};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";

fn soft() -> TestPasskey {
    TestPasskey::new().unwrap()
}

fn settings() -> Option<WebauthnSettings> {
    Some(WebauthnSettings::parse(TEST_ORIGIN, None, "Ledger Lane").unwrap())
}

fn ctx() -> EventContext {
    let ip: IpAddr = "198.51.100.71".parse().unwrap();
    EventContext::new(ip, Some("Phone/9.0"), false)
}

async fn person(db: &Db, email: &str) -> UserId {
    let input = SignupInput {
        email: email.into(),
        password: PASSWORD.into(),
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

async fn enroll(db: &Db, key: &mut TestPasskey, user: UserId) -> Uuid {
    let (ceremony, options) = start_registration(db, settings().as_ref(), user)
        .await
        .unwrap();
    let credential = key.register(&options).unwrap();
    let new = NewPasskey {
        ceremony: &ceremony,
        credential: &credential,
        name: "Phone",
    };
    let view = finish_registration(db, settings().as_ref(), user, new, &ctx()).await;
    view.unwrap().id
}

async fn password(db: &Db, email: &str) -> LoginOutcome {
    let input = LoginInput {
        email: email.into(),
        password: PASSWORD.into(),
        ip: "198.51.100.71".parse().unwrap(),
        user_agent: None,
        device: None,
    };
    login(db, None, input).await.unwrap()
}

async fn events(db: &Db) -> Vec<(String, Option<Uuid>)> {
    sqlx::query_as("SELECT kind, user_id FROM auth_events ORDER BY id")
        .fetch_all(db.pool())
        .await
        .unwrap()
}

async fn clear_events(db: &Db) {
    sqlx::query("DELETE FROM auth_events")
        .execute(db.pool())
        .await
        .unwrap();
}

async fn failures(db: &Db, scope: &str, key: [u8; 32]) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM login_attempts WHERE scope = $1 AND key_hash = $2")
        .bind(scope)
        .bind(key.as_slice())
        .fetch_one(db.pool())
        .await
        .unwrap()
}

fn ceremony_invalid() -> AppError {
    AppError::BadRequest {
        code: CEREMONY_INVALID,
        message: "The passkey request has expired or was already used".into(),
    }
}

fn kind(name: &str, user: UserId) -> (String, Option<Uuid>) {
    (name.into(), Some(user.as_uuid()))
}

async fn reauth(
    db: &Db,
    key: &mut TestPasskey,
    user: UserId,
    session: &Token,
) -> Result<Vec<u8>, AppError> {
    let (ceremony, options) = start_reauth(db, settings().as_ref(), user).await?;
    let credential = key.sign_own(&options).unwrap();
    let input = PasskeyReauth {
        session,
        ceremony: &ceremony,
        credential: &credential,
    };
    finish_reauth(db, settings().as_ref(), user, input, &ctx()).await?;
    let raw_id = credential["rawId"].as_str().unwrap();
    Ok(URL_SAFE_NO_PAD.decode(raw_id).unwrap())
}

async fn session_info(db: &Db, token: &Token) -> SessionInfo {
    resolve_session(db, token).await.unwrap().unwrap()
}

#[tokio::test]
async fn r6_a_passkey_refreshes_the_session_of_its_owner_only() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    let mut ann_key = soft();
    let mut bob_key = soft();
    assert_eq!(
        start_reauth(db, settings().as_ref(), ann).await.map(|_| ()),
        Err(AppError::NotFound)
    );
    enroll(db, &mut ann_key, ann).await;
    enroll(db, &mut ann_key, ann).await;
    enroll(db, &mut bob_key, bob).await;
    let LoginOutcome::SignedIn(session) = password(db, "ann@example.com").await else {
        unreachable!("no second factor is configured");
    };
    let token = session.session.token;
    sqlx::query("UPDATE sessions SET authenticated_at = now() - interval '1 hour'")
        .execute(db.pool())
        .await
        .unwrap();
    let backdated = session_info(db, &token).await;
    assert!(!backdated.fresh);
    let (_, options) = start_reauth(db, settings().as_ref(), ann).await.unwrap();
    let wire = serde_json::to_value(&options).unwrap();
    assert_eq!(wire["publicKey"]["userVerification"], "required");
    assert_eq!(
        wire["publicKey"]["allowCredentials"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    clear_events(db).await;
    let stolen = reauth(db, &mut bob_key, ann, &token).await;
    assert_eq!(stolen, Err(AppError::Unauthorized));
    assert_eq!(events(db).await, [kind("reauth_failed", ann)]);
    assert_eq!(failures(db, "reauth", reauth_key(ann)).await, 1);
    assert_eq!(session_info(db, &token).await, backdated);
    clear_events(db).await;
    let signed = reauth(db, &mut ann_key, ann, &token).await.unwrap();
    assert_eq!(events(db).await, [kind("reauthenticated", ann)]);
    let stepped_up = session_info(db, &token).await;
    assert!(stepped_up.fresh);
    assert!(stepped_up.authenticated_at > backdated.authenticated_at);
    let used: Vec<(Vec<u8>, bool)> = sqlx::query_as(
        "SELECT credential_id, (passkey #>> '{cred,counter}')::bigint > 0 FROM passkeys \
         WHERE user_id = $1 AND last_used_at IS NOT NULL",
    )
    .bind(ann.as_uuid())
    .fetch_all(db.pool())
    .await
    .unwrap();
    assert_eq!(used, [(signed, true)]);
    let (ceremony, options) = start_reauth(db, settings().as_ref(), ann).await.unwrap();
    let credential = ann_key.sign(&options).unwrap();
    let crossed = PasskeyReauth {
        session: &token,
        ceremony: &ceremony,
        credential: &credential,
    };
    let wrong_user = finish_reauth(db, settings().as_ref(), bob, crossed, &ctx()).await;
    assert_eq!(wrong_user, Err(ceremony_invalid()));
    let unknown = PasskeyReauth {
        session: &Token::generate(),
        ceremony: &ceremony,
        credential: &credential,
    };
    let no_session = finish_reauth(db, settings().as_ref(), ann, unknown, &ctx()).await;
    assert_eq!(no_session, Err(AppError::Unauthorized));
    for _ in 0..5 {
        assert!(reauth(db, &mut bob_key, ann, &token).await.is_err());
    }
    let blocked = start_reauth(db, settings().as_ref(), ann).await;
    assert_eq!(blocked.map(|_| ()), Err(AppError::RateLimited));
    sqlx::query("DELETE FROM login_attempts")
        .execute(db.pool())
        .await
        .unwrap();
    sqlx::query("UPDATE users SET disabled_at = now()")
        .execute(db.pool())
        .await
        .unwrap();
    let disabled = reauth(db, &mut ann_key, ann, &token).await;
    assert_eq!(disabled, Err(AppError::Unauthorized));
    test.drop_db().await.unwrap();
}
