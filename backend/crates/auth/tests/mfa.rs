#![cfg(test)]

use std::net::IpAddr;

use auth::codes::{
    CURRENT_PASSWORD_INVALID, MFA_ALREADY_ENABLED, MFA_CODE_INVALID, MFA_NOT_PENDING,
    MFA_UNAVAILABLE,
};
use auth::mfa::{current_step, normalize_code, recovery_hash};
use auth::sealed::{open, seal};
use auth::throttle::mfa_key;
use auth::totp::{base32_decode, format_code, otpauth_uri, totp};
use auth::{
    EventContext, LoginInput, LoginOutcome, MfaStatus, PasswordPolicy, RecoveryCodes, SignupInput,
    complete_mfa, confirm_totp, disable_totp, login, mfa_status, regenerate_recovery_codes, signup,
    start_totp,
};
use config::DataKey;
use db::{Db, TestDb};
use kernel::Code;
use kernel::{AppError, FieldError, UserId};

const PASSWORD: &str = "correct horse battery";
const ISSUER: &str = "Test App";

fn key() -> DataKey {
    DataKey::new(*b"test-key-test-key-test-key-test!")
}

fn ctx() -> EventContext {
    EventContext::new(ip("198.51.100.7"), Some("Fictional/5.0"), false)
}

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

async fn person(db: &Db, email: &str) -> UserId {
    let input = SignupInput {
        email: email.into(),
        password: PASSWORD.into(),
        display_name: "Kim Fictional".into(),
        organization_name: "Fictional Works".into(),
    };
    signup(
        db,
        &PasswordPolicy::default(),
        None,
        input,
        &EventContext::new(ip("192.0.2.30"), None, false),
    )
    .await
    .unwrap()
    .signed_in()
    .unwrap()
    .user_id
}

async fn begin(db: &Db, user: UserId) -> [u8; 20] {
    let setup = start_totp(db, Some(&key()), user, ISSUER).await.unwrap();
    let secret: [u8; 20] = base32_decode(&setup.secret_base32)
        .unwrap()
        .try_into()
        .unwrap();
    secret
}

fn code_now(secret: &[u8; 20]) -> String {
    format_code(totp(secret, current_step()))
}

async fn rewind(db: &Db, user: UserId) {
    sqlx::query("UPDATE user_totp SET last_step = NULL WHERE user_id = $1")
        .bind(user.as_uuid())
        .execute(db.pool())
        .await
        .unwrap();
}

async fn enable(db: &Db, user: UserId) -> ([u8; 20], RecoveryCodes) {
    let secret = begin(db, user).await;
    let codes = confirm_totp(db, Some(&key()), user, &code_now(&secret), &ctx())
        .await
        .unwrap();
    rewind(db, user).await;
    (secret, codes)
}

async fn count(db: &Db, sql: &str, user: UserId) -> i64 {
    sqlx::query_scalar(sql)
        .bind(user.as_uuid())
        .fetch_one(db.pool())
        .await
        .unwrap()
}

async fn events(db: &Db, user: UserId, kind: &str) -> i64 {
    let sql = format!("SELECT count(*) FROM auth_events WHERE user_id = $1 AND kind = '{kind}'");
    count(db, &sql, user).await
}

async fn failures(db: &Db, user: UserId) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM login_attempts WHERE scope = 'mfa' AND key_hash = $1")
        .bind(mfa_key(user).as_slice())
        .fetch_one(db.pool())
        .await
        .unwrap()
}

async fn sealed_of(db: &Db, user: UserId) -> Vec<u8> {
    sqlx::query_scalar("SELECT secret_sealed FROM user_totp WHERE user_id = $1")
        .bind(user.as_uuid())
        .fetch_one(db.pool())
        .await
        .unwrap()
}

fn field_error(field: &str, code: Code, message: &str) -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: field.into(),
            code,
            detail: None,
            message: message.into(),
        }],
    }
}

fn wrong_code() -> AppError {
    field_error("code", MFA_CODE_INVALID, "The code is not valid")
}

fn unavailable() -> AppError {
    AppError::ServiceUnavailable {
        code: MFA_UNAVAILABLE,
    }
}

fn status(enabled: bool, pending: bool, recovery_codes_left: i64) -> MfaStatus {
    MfaStatus {
        enabled,
        pending,
        recovery_codes_left,
    }
}

#[test]
fn r4_sealing_binds_the_user_id_and_the_key() {
    let ann = UserId::new();
    let bob = UserId::new();
    let sealed = seal(&key(), ann, b"plain secret").unwrap();
    assert_eq!(sealed.len(), 12 + 12 + 16);
    assert!(!sealed.windows(12).any(|part| part == b"plain secret"));
    assert_eq!(open(&key(), ann, &sealed).unwrap(), b"plain secret");
    assert_ne!(
        seal(&key(), ann, b"plain secret").unwrap()[..12],
        sealed[..12]
    );
    assert!(matches!(
        open(&key(), bob, &sealed),
        Err(AppError::Internal(_))
    ));
    let other = DataKey::new([9u8; 32]);
    assert!(matches!(
        open(&other, ann, &sealed),
        Err(AppError::Internal(_))
    ));
    let mut tampered = sealed.clone();
    tampered[20] ^= 1;
    assert!(matches!(
        open(&key(), ann, &tampered),
        Err(AppError::Internal(_))
    ));
    for length in [0, 11, 12, 27] {
        let short = &sealed[..length];
        assert!(matches!(
            open(&key(), ann, short),
            Err(AppError::Internal(_))
        ));
    }
    let empty = seal(&key(), ann, b"").unwrap();
    assert_eq!(empty.len(), 28);
    assert_eq!(open(&key(), ann, &empty).unwrap(), b"");
}

#[test]
fn r6_codes_are_normalized_and_hashed() {
    assert_eq!(normalize_code(" abcd-efgh ijkl-mnop "), "ABCDEFGHIJKLMNOP");
    assert_eq!(normalize_code("123 456"), "123456");
    let expected: [u8; 32] = [
        0x8d, 0x96, 0x9e, 0xef, 0x6e, 0xca, 0xd3, 0xc2, 0x9a, 0x3a, 0x62, 0x92, 0x80, 0xe6, 0x86,
        0xcf, 0x0c, 0x3f, 0x5d, 0x5a, 0x86, 0xaf, 0xf3, 0xca, 0x12, 0x02, 0x0c, 0x92, 0x3a, 0xdc,
        0x6c, 0x92,
    ];
    assert_eq!(recovery_hash("123456"), expected);
}

#[tokio::test]
async fn e3_without_a_key_everything_is_unavailable() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    assert_eq!(start_totp(db, None, ann, ISSUER).await, Err(unavailable()));
    assert_eq!(
        count(db, "SELECT count(*) FROM user_totp WHERE user_id = $1", ann).await,
        0
    );
    let secret = begin(db, ann).await;
    let code = code_now(&secret);
    let confirm = confirm_totp(db, None, ann, &code, &ctx()).await;
    assert_eq!(confirm, Err(unavailable()));
    assert_eq!(mfa_status(db, ann).await.unwrap(), status(false, true, 0));
    let (secret, codes) = enable(db, ann).await;
    let code = code_now(&secret);
    let regenerate = regenerate_recovery_codes(db, None, ann, &code, &ctx()).await;
    assert_eq!(regenerate, Err(unavailable()));
    let disable = disable_totp(db, None, ann, PASSWORD, &codes.codes[0], &ctx()).await;
    assert_eq!(disable, Err(unavailable()));
    assert_eq!(mfa_status(db, ann).await.unwrap(), status(true, false, 10));
    let input = LoginInput {
        email: "ann@example.com".into(),
        password: PASSWORD.into(),
        ip: ip("192.0.2.31"),
        user_agent: None,
        device: None,
    };
    let LoginOutcome::MfaRequired { challenge, .. } = login(db, None, input).await.unwrap() else {
        panic!("the password alone signed in");
    };
    let completed = complete_mfa(db, None, &challenge, &code_now(&secret), &ctx()).await;
    assert_eq!(completed.unwrap_err(), unavailable());
    assert_eq!(
        count(db, "SELECT count(*) FROM sessions WHERE user_id = $1", ann).await,
        1
    );
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_start_seals_a_pending_secret_and_replaces_an_earlier_one() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann.fictional@example.com").await;
    assert_eq!(mfa_status(db, ann).await.unwrap(), status(false, false, 0));
    let setup = start_totp(db, Some(&key()), ann, ISSUER).await.unwrap();
    assert_eq!(setup.secret_base32.len(), 32);
    let first: [u8; 20] = base32_decode(&setup.secret_base32)
        .unwrap()
        .try_into()
        .unwrap();
    let uri = otpauth_uri(ISSUER, "ann.fictional@example.com", &first);
    assert_eq!(setup.otpauth_uri, uri);
    let sealed = sealed_of(db, ann).await;
    assert_eq!(sealed.len(), 12 + 20 + 16);
    assert_eq!(open(&key(), ann, &sealed).unwrap(), first);
    assert_eq!(mfa_status(db, ann).await.unwrap(), status(false, true, 0));
    let sql = "SELECT count(*) FROM user_totp WHERE user_id = $1 \
               AND confirmed_at IS NULL AND last_step IS NULL";
    assert_eq!(count(db, sql, ann).await, 1);
    let second = begin(db, ann).await;
    assert_ne!(second, first);
    assert_eq!(
        open(&key(), ann, &sealed_of(db, ann).await).unwrap(),
        second
    );
    let stale = format_code(totp(&first, current_step()));
    let refused = confirm_totp(db, Some(&key()), ann, &stale, &ctx()).await;
    assert_eq!(refused, Err(wrong_code()));
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_confirm_needs_a_pending_setup_and_a_valid_code() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let not_pending = AppError::Conflict {
        code: MFA_NOT_PENDING,
        message: "No two-factor setup is waiting for confirmation".into(),
    };
    let early = confirm_totp(db, Some(&key()), ann, "123456", &ctx()).await;
    assert_eq!(early, Err(not_pending.clone()));
    let secret = begin(db, ann).await;
    let wrong = format_code((totp(&secret, current_step()) + 1) % 1_000_000);
    let refused = confirm_totp(db, Some(&key()), ann, &wrong, &ctx()).await;
    assert_eq!(refused, Err(wrong_code()));
    assert_eq!(events(db, ann, "mfa_failed").await, 1);
    assert_eq!(failures(db, ann).await, 1);
    assert_eq!(mfa_status(db, ann).await.unwrap(), status(false, true, 0));
    let step = current_step();
    let spaced = format_code(totp(&secret, step));
    let spaced = format!("{} {}", spaced.get(..3).unwrap(), spaced.get(3..).unwrap());
    let codes = confirm_totp(db, Some(&key()), ann, &spaced, &ctx())
        .await
        .unwrap();
    assert_eq!(failures(db, ann).await, 0);
    assert_eq!(events(db, ann, "mfa_enabled").await, 1);
    assert_eq!(mfa_status(db, ann).await.unwrap(), status(true, false, 10));
    let last: Option<i64> =
        sqlx::query_scalar("SELECT last_step FROM user_totp WHERE user_id = $1")
            .bind(ann.as_uuid())
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert!(last.is_some_and(|last| (step - 1..=step + 1).contains(&last)));
    for code in &codes.codes {
        assert_eq!(code.len(), 19, "{code}");
        let parts: Vec<&str> = code.split('-').collect();
        assert_eq!(parts.len(), 4, "{code}");
        assert!(parts.iter().all(|part| part.len() == 4));
        let raw = normalize_code(code);
        assert!(
            base32_decode(&raw).is_some_and(|bytes| bytes.len() == 10),
            "{code}"
        );
        let sql = "SELECT count(*) FROM recovery_codes WHERE user_id = $1 AND code_hash = $2";
        let stored: i64 = sqlx::query_scalar(sql)
            .bind(ann.as_uuid())
            .bind(recovery_hash(&raw).as_slice())
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(stored, 1, "{code}");
    }
    let mut unique = codes.codes.to_vec();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 10);
    let again = confirm_totp(db, Some(&key()), ann, &code_now(&secret), &ctx()).await;
    assert_eq!(again, Err(not_pending));
    let already = start_totp(db, Some(&key()), ann, ISSUER).await;
    let conflict = AppError::Conflict {
        code: MFA_ALREADY_ENABLED,
        message: "Two-factor authentication is already enabled".into(),
    };
    assert_eq!(already, Err(conflict));
    assert_eq!(
        open(&key(), ann, &sealed_of(db, ann).await).unwrap(),
        secret
    );
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_a_secret_moved_to_another_user_fails_to_open() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    let secret = begin(db, ann).await;
    begin(db, bob).await;
    sqlx::query(
        "UPDATE user_totp SET secret_sealed = \
         (SELECT secret_sealed FROM user_totp WHERE user_id = $1) WHERE user_id = $2",
    )
    .bind(ann.as_uuid())
    .bind(bob.as_uuid())
    .execute(db.pool())
    .await
    .unwrap();
    let moved = confirm_totp(db, Some(&key()), bob, &code_now(&secret), &ctx()).await;
    assert!(matches!(moved, Err(AppError::Internal(_))), "{moved:?}");
    assert_eq!(mfa_status(db, bob).await.unwrap(), status(false, true, 0));
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_disable_needs_the_password_and_a_code() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    let (secret, codes) = enable(db, ann).await;
    let (_, bob_codes) = enable(db, bob).await;
    let data_key = key();
    let k = Some(&data_key);
    let code = code_now(&secret);
    let wrong_password = disable_totp(db, k, ann, "wrong password!", &code, &ctx()).await;
    let invalid = field_error(
        "current_password",
        CURRENT_PASSWORD_INVALID,
        "Current password is incorrect",
    );
    assert_eq!(wrong_password, Err(invalid));
    let foreign = disable_totp(db, k, ann, PASSWORD, &bob_codes.codes[0], &ctx()).await;
    assert_eq!(foreign, Err(wrong_code()));
    assert_eq!(events(db, ann, "mfa_failed").await, 2);
    assert_eq!(failures(db, ann).await, 2);
    assert_eq!(mfa_status(db, ann).await.unwrap(), status(true, false, 10));
    disable_totp(db, k, ann, PASSWORD, &code_now(&secret), &ctx())
        .await
        .unwrap();
    assert_eq!(mfa_status(db, ann).await.unwrap(), status(false, false, 0));
    assert_eq!(
        count(
            db,
            "SELECT count(*) FROM recovery_codes WHERE user_id = $1",
            ann
        )
        .await,
        0
    );
    assert_eq!(events(db, ann, "mfa_disabled").await, 1);
    assert_eq!(failures(db, ann).await, 0);
    let again = disable_totp(db, k, ann, PASSWORD, &codes.codes[0], &ctx()).await;
    assert_eq!(again, Err(wrong_code()));
    let lower = bob_codes.codes[1].to_lowercase();
    disable_totp(db, k, bob, PASSWORD, &lower, &ctx())
        .await
        .unwrap();
    assert_eq!(mfa_status(db, bob).await.unwrap(), status(false, false, 0));
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_regenerating_needs_a_totp_code_and_replaces_every_code() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let (secret, old) = enable(db, ann).await;
    let data_key = key();
    let k = Some(&data_key);
    let with_recovery = regenerate_recovery_codes(db, k, ann, &old.codes[0], &ctx()).await;
    assert_eq!(with_recovery, Err(wrong_code()));
    assert_eq!(mfa_status(db, ann).await.unwrap(), status(true, false, 10));
    let fresh = code_now(&secret);
    let new = regenerate_recovery_codes(db, k, ann, &fresh, &ctx())
        .await
        .unwrap();
    assert_eq!(events(db, ann, "recovery_codes_regenerated").await, 1);
    assert_eq!(mfa_status(db, ann).await.unwrap(), status(true, false, 10));
    for code in &old.codes {
        assert!(!new.codes.contains(code));
        let disable = disable_totp(db, k, ann, PASSWORD, code, &ctx()).await;
        assert_eq!(disable, Err(wrong_code()));
        sqlx::query("DELETE FROM login_attempts")
            .execute(db.pool())
            .await
            .unwrap();
    }
    let replay = regenerate_recovery_codes(db, k, ann, &fresh, &ctx()).await;
    assert_eq!(replay, Err(wrong_code()));
    disable_totp(db, k, ann, PASSWORD, &new.codes[9], &ctx())
        .await
        .unwrap();
    let off = regenerate_recovery_codes(db, k, ann, &code_now(&secret), &ctx()).await;
    assert_eq!(off, Err(wrong_code()));
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_five_wrong_codes_per_user_then_429() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    let (secret, codes) = enable(db, ann).await;
    let data_key = key();
    let k = Some(&data_key);
    let wrong = format_code((totp(&secret, current_step()) + 500_000) % 1_000_000);
    for _ in 0..4 {
        let refused = regenerate_recovery_codes(db, k, ann, &wrong, &ctx()).await;
        assert_eq!(refused, Err(wrong_code()));
    }
    let password = disable_totp(db, k, ann, "wrong password!", &codes.codes[0], &ctx()).await;
    assert!(matches!(password, Err(AppError::Validation { .. })));
    assert_eq!(failures(db, ann).await, 5);
    let blocked = regenerate_recovery_codes(db, k, ann, &code_now(&secret), &ctx()).await;
    assert_eq!(blocked, Err(AppError::RateLimited));
    let blocked = disable_totp(db, k, ann, "wrong password!", &codes.codes[0], &ctx()).await;
    assert_eq!(blocked, Err(AppError::RateLimited));
    let blocked = disable_totp(db, k, ann, PASSWORD, &codes.codes[0], &ctx()).await;
    assert_eq!(blocked, Err(AppError::RateLimited));
    assert_eq!(failures(db, ann).await, 5);
    assert_eq!(mfa_status(db, ann).await.unwrap(), status(true, false, 10));
    let bob_secret = begin(db, bob).await;
    let blocked_ann = confirm_totp(db, k, ann, &code_now(&secret), &ctx()).await;
    assert_eq!(blocked_ann, Err(AppError::RateLimited));
    confirm_totp(db, k, bob, &code_now(&bob_secret), &ctx())
        .await
        .unwrap();
    test.drop_db().await.unwrap();
}
