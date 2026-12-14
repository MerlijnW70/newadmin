#![cfg(test)]

use std::net::IpAddr;
use std::time::Duration;

use auth::account_mail::{BATCH, MAX_ATTEMPTS, UNREADABLE, enqueue};
use auth::account_mail_text::MailText;
use auth::sealed::open;
use auth::{
    EventContext, Handled, MailKind, MailSetup, Outcome, PasswordPolicy, SignupInput, Token,
    deliver_due, signup,
};
use config::DataKey;
use db::{Db, TestDb};
use kernel::UserId;
use mail_transport::{MailError, Mailbox, MemoryMailer};
use uuid::Uuid;

const ORIGIN: &str = "https://app.example.com";
const WAIT: Duration = Duration::from_secs(30);

fn key() -> DataKey {
    DataKey::new(*b"test-key-test-key-test-key-test!")
}

fn from() -> Mailbox {
    Mailbox::named("Test App", "noreply@example.com")
}

async fn person(db: &Db, email: &str) -> UserId {
    let input = SignupInput {
        email: email.into(),
        password: Token::generate().encode(),
        display_name: "Ann Fictional".into(),
        organization_name: "Fictional Works".into(),
    };
    let ip: IpAddr = "192.0.2.4".parse().unwrap();
    let context = EventContext::new(ip, None, false);
    signup(db, &PasswordPolicy::default(), None, input, &context)
        .await
        .unwrap()
        .signed_in()
        .unwrap()
        .user_id
}

async fn queue(db: &Db, user: UserId, body: &str) -> Uuid {
    let text = MailText {
        subject: "Subject line".into(),
        body: body.into(),
    };
    let mut tx = db.system_tx().await.unwrap();
    let id = enqueue(tx.conn(), &key(), user, MailKind::LoginAlert, &text)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    id
}

async fn deliver(db: &Db, mailer: &MemoryMailer) -> Vec<Handled> {
    let (key, from) = (key(), from());
    let round = deliver_due(db, &key, mailer, &from);
    tokio::time::timeout(WAIT, round).await.unwrap().unwrap()
}

type Row = (String, i32, Option<Vec<u8>>, Option<String>, bool, bool);

async fn row(db: &Db, id: Uuid) -> Row {
    let sql = "SELECT status, attempts, sealed_body, error_code, sent_at IS NOT NULL, \
               next_attempt_at > now() FROM account_mails WHERE id = $1";
    sqlx::query_as(sql)
        .bind(id)
        .fetch_one(db.pool())
        .await
        .unwrap()
}

async fn make_due(db: &Db) {
    let sql = "UPDATE account_mails SET next_attempt_at = now() - interval '1 second'";
    sqlx::query(sql).execute(db.pool()).await.unwrap();
}

#[tokio::test]
async fn r2_e2_bodies_are_sealed_and_wiped_once_sent() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db, "ann@example.com").await;
    let id = queue(db, user, "secret body with a link").await;
    let (status, attempts, sealed, error, sent, later) = row(db, id).await;
    assert_eq!(
        (status.as_str(), attempts, error, sent, later),
        ("queued", 0, None, false, false)
    );
    let sealed = sealed.unwrap();
    assert!(!sealed.windows(6).any(|window| window == b"secret"));
    let opened = open(&key(), user, &sealed).unwrap();
    assert_eq!(opened, b"secret body with a link");
    let other = UserId::new();
    assert!(open(&key(), other, &sealed).is_err());
    let mailer = MemoryMailer::new();
    let handled = deliver(db, &mailer).await;
    let expected = Handled {
        id,
        kind: "login_alert".into(),
        outcome: Outcome::Sent,
    };
    assert_eq!(handled, [expected]);
    let sent = mailer.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].id, id);
    assert_eq!(sent[0].from, from());
    assert_eq!(sent[0].reply_to, None);
    assert_eq!(sent[0].to, ["ann@example.com"]);
    assert!(sent[0].cc.is_empty());
    assert_eq!(sent[0].subject, "Subject line");
    assert_eq!(sent[0].text_body, "secret body with a link");
    assert!(sent[0].attachments.is_empty());
    let (status, attempts, sealed, error, sent, _) = row(db, id).await;
    assert_eq!(
        (status.as_str(), attempts, sealed, error, sent),
        ("sent", 1, None, None, true)
    );
    assert!(deliver(db, &mailer).await.is_empty());
    assert_eq!(mailer.sent().len(), 1);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r2_a_permanent_failure_wipes_the_body() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db, "ann@example.com").await;
    let id = queue(db, user, "body").await;
    let mailer = MemoryMailer::new();
    mailer.fail(MailError::Permanent(mail_transport::mailer::SMTP_REJECTED));
    let handled = deliver(db, &mailer).await;
    assert_eq!(handled[0].outcome, Outcome::Failed);
    let (status, attempts, sealed, error, sent, _) = row(db, id).await;
    let error = error.as_deref();
    let failed = (status.as_str(), attempts, sealed, error, sent);
    assert_eq!(
        failed,
        ("failed", 1, None, Some("mail_smtp_rejected"), false)
    );
    assert!(mailer.sent().is_empty());
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r2_retries_back_off_and_the_eighth_attempt_fails() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db, "ann@example.com").await;
    let id = queue(db, user, "body").await;
    let mailer = MemoryMailer::new();
    for attempt in 1..MAX_ATTEMPTS {
        mailer.fail(MailError::Retryable(mail_transport::mailer::SMTP_DEFERRED));
        let handled = deliver(db, &mailer).await;
        assert_eq!(handled[0].outcome, Outcome::Retry);
        let (status, attempts, sealed, error, sent, later) = row(db, id).await;
        assert_eq!(
            (status.as_str(), attempts, sent, later),
            ("queued", attempt, false, true)
        );
        assert!(sealed.is_some());
        assert_eq!(error.as_deref(), Some("mail_smtp_deferred"));
        assert!(deliver(db, &mailer).await.is_empty());
        make_due(db).await;
    }
    mailer.fail(MailError::Retryable(mail_transport::mailer::SMTP_DEFERRED));
    let handled = deliver(db, &mailer).await;
    assert_eq!(handled[0].outcome, Outcome::Failed);
    let (status, attempts, sealed, _, _, _) = row(db, id).await;
    assert_eq!((status.as_str(), attempts, sealed), ("failed", 8, None));
    make_due(db).await;
    assert!(deliver(db, &mailer).await.is_empty());
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r2_the_backoff_follows_the_outbox_schedule() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db, "ann@example.com").await;
    let id = queue(db, user, "body").await;
    let mailer = MemoryMailer::new();
    for _ in 0..4 {
        mailer.fail(MailError::Retryable(mail_transport::mailer::SMTP_DEFERRED));
        deliver(db, &mailer).await;
        make_due(db).await;
    }
    mailer.fail(MailError::Retryable(mail_transport::mailer::SMTP_DEFERRED));
    let before: f64 = sqlx::query_scalar("SELECT extract(epoch FROM now())::float8")
        .fetch_one(db.pool())
        .await
        .unwrap();
    deliver(db, &mailer).await;
    let sql = "SELECT extract(epoch FROM next_attempt_at)::float8 FROM account_mails";
    let next: f64 = sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap();
    let expected = outbox::backoff::backoff(5, id, "account_mail").as_secs_f64();
    let waited = next - before;
    assert!(
        waited >= expected && waited < expected + 5.0,
        "{waited} vs {expected}"
    );
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r2_a_body_that_cannot_be_opened_fails_without_sending() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db, "ann@example.com").await;
    let id = queue(db, user, "body").await;
    let mailer = MemoryMailer::new();
    let wrong = DataKey::new(*b"other-key-other-key-other-key-ok");
    let handled = deliver_due(db, &wrong, &mailer, &from()).await.unwrap();
    assert_eq!(handled[0].outcome, Outcome::Failed);
    let (status, _, sealed, error, _, _) = row(db, id).await;
    assert_eq!(
        (status.as_str(), sealed, error.as_deref()),
        ("failed", None, Some(UNREADABLE.as_str()))
    );
    assert!(mailer.sent().is_empty());
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r2_a_round_claims_at_most_twenty_due_unlocked_mails() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db, "ann@example.com").await;
    let mut ids = Vec::new();
    for n in 0..BATCH + 2 {
        ids.push(queue(db, user, &format!("body {n}")).await);
    }
    make_due(db).await;
    let sql = "UPDATE account_mails SET attempts = 1, \
               next_attempt_at = now() + interval '1 hour' WHERE id = $1";
    sqlx::query(sql)
        .bind(ids[0])
        .execute(db.pool())
        .await
        .unwrap();
    let mut locker = db.pool().begin().await.unwrap();
    let sql = "SELECT id FROM account_mails WHERE id = $1 FOR UPDATE";
    sqlx::query(sql)
        .bind(ids[1])
        .execute(&mut *locker)
        .await
        .unwrap();
    let mailer = MemoryMailer::new();
    let first = deliver(db, &mailer).await;
    assert_eq!(first.len(), 20);
    assert!(
        first
            .iter()
            .all(|mail| mail.id != ids[0] && mail.id != ids[1])
    );
    locker.rollback().await.unwrap();
    let second = deliver(db, &mailer).await;
    let ids_sent: Vec<Uuid> = second.iter().map(|mail| mail.id).collect();
    assert_eq!(second.len(), 1);
    assert_eq!(ids_sent, [ids[1]]);
    assert_eq!(BATCH, 20);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r2_a_fresh_mail_is_due_even_when_the_clock_stepped_back() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db, "ann@example.com").await;
    let failed = queue(db, user, "failed once").await;
    let mailer = MemoryMailer::new();
    mailer.fail(MailError::Retryable(mail_transport::mailer::SMTP_DEFERRED));
    assert_eq!(deliver(db, &mailer).await[0].outcome, Outcome::Retry);
    let fresh = queue(db, user, "fresh").await;
    let sql = "UPDATE account_mails SET next_attempt_at = now() + interval '1 hour'";
    sqlx::query(sql).execute(db.pool()).await.unwrap();
    let handled = deliver(db, &mailer).await;
    let expected = Handled {
        id: fresh,
        kind: "login_alert".into(),
        outcome: Outcome::Sent,
    };
    assert_eq!(handled, [expected]);
    let sent: Vec<Uuid> = mailer.sent().iter().map(|mail| mail.id).collect();
    assert_eq!(sent, [fresh]);
    let (status, attempts, sealed, _, _, later) = row(db, failed).await;
    assert_eq!((status.as_str(), attempts, later), ("queued", 1, true));
    assert!(sealed.is_some());
    assert!(deliver(db, &mailer).await.is_empty());
    assert_eq!(mailer.sent().len(), 1);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e1_two_pollers_at_once_send_each_mail_once() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db, "ann@example.com").await;
    let mut ids = Vec::new();
    for n in 0..6 {
        ids.push(queue(db, user, &format!("body {n}")).await);
    }
    let mailer = MemoryMailer::new();
    let (key, from) = (key(), from());
    let rounds = async {
        tokio::join!(
            deliver_due(db, &key, &mailer, &from),
            deliver_due(db, &key, &mailer, &from)
        )
    };
    let (first, second) = tokio::time::timeout(WAIT, rounds).await.unwrap();
    let mut handled: Vec<Uuid> = first.unwrap().iter().map(|mail| mail.id).collect();
    handled.extend(second.unwrap().iter().map(|mail| mail.id));
    let mut sent: Vec<Uuid> = mailer.sent().iter().map(|mail| mail.id).collect();
    handled.sort();
    sent.sort();
    ids.sort();
    assert_eq!(handled, ids);
    assert_eq!(sent, ids);
    assert!(deliver(db, &mailer).await.is_empty());
    assert_eq!(mailer.sent().len(), 6);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r2_verification_mails_follow_the_locale() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let setup = MailSetup {
        key: &key,
        origin: ORIGIN,
    };
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    sqlx::query("UPDATE users SET locale = 'en' WHERE id = $1")
        .bind(bob.as_uuid())
        .execute(db.pool())
        .await
        .unwrap();
    for user in [ann, bob] {
        auth::resend_verification(db, Some(setup), user)
            .await
            .unwrap();
    }
    let mailer = MemoryMailer::new();
    deliver(db, &mailer).await;
    let mut sent: Vec<(String, String)> = mailer
        .sent()
        .into_iter()
        .map(|mail| (mail.to[0].clone(), mail.subject))
        .collect();
    sent.sort();
    let expected = [
        (
            "ann@example.com".to_string(),
            "Bevestig je e-mailadres".to_string(),
        ),
        (
            "bob@example.com".to_string(),
            "Confirm your email address".to_string(),
        ),
    ];
    assert_eq!(sent, expected);
    test_db.drop_db().await.unwrap();
}
