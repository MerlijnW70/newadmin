#![cfg(test)]

use std::net::IpAddr;

use auth::{
    EventContext, PasswordPolicy, STEP_UP_WINDOW, SignupInput, Token, reauthenticate,
    resolve_session, signup,
};
use db::{Db, TestDb};
use kernel::UserId;

const PASSWORD: &str = "correct horse battery";

fn ctx() -> EventContext {
    let ip: IpAddr = "203.0.113.30".parse().unwrap();
    EventContext::new(ip, Some("Fictional/5.0"), false)
}

async fn person(db: &Db) -> (UserId, Token) {
    let input = SignupInput {
        email: "ann@example.com".into(),
        password: PASSWORD.into(),
        display_name: "Ann Fictional".into(),
        organization_name: "Fictional Works".into(),
    };
    let made = signup(db, &PasswordPolicy::default(), None, input, &ctx())
        .await
        .unwrap()
        .signed_in()
        .unwrap();
    (made.user_id, made.session.token)
}

async fn shift(db: &Db, token: &Token, seconds: f64) {
    sqlx::query(
        "UPDATE sessions SET authenticated_at = now() + make_interval(secs => $2) \
         WHERE token_hash = $1",
    )
    .bind(token.hash().as_slice())
    .bind(seconds)
    .execute(db.pool())
    .await
    .unwrap();
}

async fn fresh(db: &Db, token: &Token) -> bool {
    resolve_session(db, token).await.unwrap().unwrap().fresh
}

fn window() -> f64 {
    STEP_UP_WINDOW.as_secs_f64()
}

#[tokio::test]
async fn r3_a_new_session_is_fresh() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let (_, token) = person(db).await;
    assert!(fresh(db, &token).await);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_a_session_older_than_the_window_is_stale_until_step_up() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let (user, token) = person(db).await;
    shift(db, &token, 60.0 - window()).await;
    assert!(fresh(db, &token).await);
    shift(db, &token, -window() - 1.0).await;
    assert!(!fresh(db, &token).await);
    reauthenticate(db, None, user, &token, PASSWORD, None, &ctx())
        .await
        .unwrap();
    assert!(fresh(db, &token).await);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e1_a_stamp_in_the_future_stays_fresh() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let (_, token) = person(db).await;
    shift(db, &token, 60.0).await;
    assert!(fresh(db, &token).await);
    test.drop_db().await.unwrap();
}
