#![cfg(test)]

use std::net::IpAddr;

use auth::mfa::current_step;
use auth::testing::{TEST_ORIGIN, TestPasskey, mark_verified};
use auth::totp::{base32_decode, format_code, totp};
use auth::{
    EventContext, LoginInput, LoginOutcome, LoginResult, MailSetup, NewPasskey, PasskeyContext,
    PasswordPolicy, SignupInput, SignupOutcome, Token, complete_mfa, confirm_totp, deliver_due,
    finish_login, finish_registration, login, signup, start_login, start_registration, start_totp,
};
use config::{DataKey, WebauthnSettings};
use db::{Db, TestDb};
use kernel::UserId;
use mail_transport::{Mailbox, MemoryMailer, OutgoingMail};

const ANN: &str = "ann@example.com";
const CHROME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/131.0 Safari/537.36";
const PEER: &str = "198.51.100.23";

fn key() -> DataKey {
    DataKey::new(*b"test-key-test-key-test-key-test!")
}

fn setup(key: &DataKey) -> MailSetup<'_> {
    MailSetup {
        key,
        origin: TEST_ORIGIN,
    }
}

fn ip() -> IpAddr {
    PEER.parse().unwrap()
}

fn ctx() -> EventContext {
    EventContext::new(ip(), Some(CHROME), false)
}

fn webauthn() -> Option<WebauthnSettings> {
    Some(WebauthnSettings::parse(TEST_ORIGIN, None, "Ledger Lane").unwrap())
}

async fn person(db: &Db, password: &str, mail: Option<MailSetup<'_>>) -> UserId {
    let input = SignupInput {
        email: ANN.into(),
        password: password.into(),
        display_name: "Ann Fictional".into(),
        organization_name: "Fictional Works".into(),
    };
    let policy = PasswordPolicy::default();
    let mailed = mail.is_some();
    let outcome = signup(db, &policy, mail, input, &ctx()).await.unwrap();
    if !mailed {
        let user = outcome.signed_in().unwrap().user_id;
        mark_verified(db, user).await.unwrap();
        return user;
    }
    assert!(matches!(outcome, SignupOutcome::Pending));
    let sql = "SELECT id FROM users WHERE email = $1";
    let id = sqlx::query_scalar(sql).bind(ANN).fetch_one(db.pool()).await;
    UserId::from_uuid(id.unwrap())
}

async fn sign_in(
    db: &Db,
    mail: Option<MailSetup<'_>>,
    password: &str,
    device: Option<Token>,
) -> LoginOutcome {
    let input = LoginInput {
        email: ANN.into(),
        password: password.into(),
        ip: ip(),
        user_agent: Some(CHROME.into()),
        device,
    };
    login(db, mail, input).await.unwrap()
}

async fn alerts(db: &Db) -> i64 {
    let sql = "SELECT count(*) FROM account_mails WHERE kind = 'login_alert'";
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn deliver(db: &Db) -> Vec<OutgoingMail> {
    let mailer = MemoryMailer::new();
    let from = Mailbox::address("noreply@example.com");
    deliver_due(db, &key(), &mailer, &from).await.unwrap();
    mailer.sent()
}

async fn amsterdam(db: &Db, format: &str) -> String {
    let sql = "SELECT to_char(now() AT TIME ZONE 'Europe/Amsterdam', $1)";
    let text: String = sqlx::query_scalar(sql)
        .bind(format)
        .fetch_one(db.pool())
        .await
        .unwrap();
    text
}

#[tokio::test]
async fn r5_a_new_device_queues_an_alert_and_a_known_one_does_not() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let password = Token::generate().encode();
    person(db, &password, None).await;
    let day = amsterdam(db, "DD-MM-YYYY").await;
    let LoginOutcome::SignedIn(first) = sign_in(db, Some(setup(&key)), &password, None).await
    else {
        unreachable!("a second factor was asked");
    };
    assert_eq!(alerts(db).await, 1);
    let device = first.device.unwrap();
    sign_in(db, Some(setup(&key)), &password, Some(device)).await;
    assert_eq!(alerts(db).await, 1);
    sign_in(db, None, &password, None).await;
    assert_eq!(alerts(db).await, 1);
    let sent = deliver(db).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].to, [ANN]);
    assert_eq!(sent[0].subject, "Nieuwe aanmelding op je account");
    let body = &sent[0].text_body;
    assert!(body.contains("Apparaat: Chrome op Windows\n"), "{body}");
    assert!(body.contains(&format!("Tijd: {day} ")), "{body}");
    assert!(body.contains("Wijzig dan meteen je wachtwoord"), "{body}");
    assert!(!body.contains(PEER), "{body}");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_alerts_follow_the_user_locale() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let password = Token::generate().encode();
    person(db, &password, None).await;
    sqlx::query("UPDATE users SET locale = 'en'")
        .execute(db.pool())
        .await
        .unwrap();
    let day = amsterdam(db, "DD Mon YYYY").await;
    sign_in(db, Some(setup(&key)), &password, None).await;
    let sent = deliver(db).await;
    assert_eq!(sent[0].subject, "New sign-in to your account");
    let body = &sent[0].text_body;
    assert!(body.contains(&format!("Time: {day}, ")), "{body}");
    assert!(body.contains("Device: Chrome on Windows\n"), "{body}");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_the_signup_session_queues_no_alert() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    person(db, &Token::generate().encode(), Some(setup(&key))).await;
    assert_eq!(alerts(db).await, 0);
    let sql = "SELECT kind FROM account_mails";
    let kinds: Vec<String> = sqlx::query_scalar(sql).fetch_all(db.pool()).await.unwrap();
    assert_eq!(kinds, ["verify_email"]);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_a_second_factor_login_on_a_new_device_queues_an_alert() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let password = Token::generate().encode();
    let user = person(db, &password, None).await;
    let started = start_totp(db, Some(&key), user, "Test App").await.unwrap();
    let secret: [u8; 20] = base32_decode(&started.secret_base32)
        .unwrap()
        .try_into()
        .unwrap();
    let code = format_code(totp(&secret, current_step()));
    let codes = confirm_totp(db, Some(&key), user, &code, &ctx())
        .await
        .unwrap();
    let mut recovery = codes.codes.into_iter();
    let mut finish = async |device: Option<Token>| -> LoginResult {
        let outcome = sign_in(db, Some(setup(&key)), &password, device).await;
        let LoginOutcome::MfaRequired { challenge, .. } = outcome else {
            unreachable!("no second factor was asked");
        };
        let code = recovery.next().unwrap();
        complete_mfa(db, Some(&key), &challenge, &code, &ctx())
            .await
            .unwrap()
    };
    let first = finish(None).await;
    assert_eq!(alerts(db).await, 1);
    finish(first.device).await;
    assert_eq!(alerts(db).await, 1);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_a_passkey_login_on_a_new_device_queues_an_alert() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let user = person(db, &Token::generate().encode(), None).await;
    let mut passkey = TestPasskey::new().unwrap();
    let settings = webauthn();
    let (ceremony, options) = start_registration(db, settings.as_ref(), user)
        .await
        .unwrap();
    let credential = passkey.register(&options).unwrap();
    let new = NewPasskey {
        ceremony: &ceremony,
        credential: &credential,
        name: "Phone",
    };
    finish_registration(db, settings.as_ref(), user, new, &ctx())
        .await
        .unwrap();
    let mut passkey_login = async |mail: Option<MailSetup<'_>>, device: Option<&Token>| {
        let (ceremony, options) = start_login(db, settings.as_ref(), ip()).await.unwrap();
        let credential = passkey.sign(&options).unwrap();
        let input = PasskeyContext {
            ip: ip(),
            user_agent: Some(CHROME),
            device,
        };
        finish_login(db, settings.as_ref(), mail, &ceremony, &credential, &input)
            .await
            .unwrap()
    };
    passkey_login(None, None).await;
    assert_eq!(alerts(db).await, 0);
    let first = passkey_login(Some(setup(&key)), None).await;
    assert_eq!(alerts(db).await, 1);
    passkey_login(Some(setup(&key)), first.device.as_ref()).await;
    assert_eq!(alerts(db).await, 1);
    test_db.drop_db().await.unwrap();
}
