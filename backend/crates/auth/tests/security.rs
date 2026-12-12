#![cfg(test)]

use std::net::IpAddr;

use auth::codes::SESSION_IS_CURRENT;
use auth::security::{DEFAULT_EVENT_LIMIT, MAX_EVENT_LIMIT, event_limit};
use auth::{
    EventContext, LoginInput, LoginResult, PasswordPolicy, SignupInput, SignupResult, Token,
    create_session, list_devices, list_events, list_sessions, login, request_context,
    resolve_session, revoke_device, revoke_other_sessions, revoke_session_by_id, rotate, signup,
};
use db::{Db, TestDb};
use kernel::{AppError, UserId};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn ctx() -> EventContext {
    EventContext::new(ip("203.0.113.5"), Some("Fictional/3.0"), false)
}

async fn person(db: &Db, email: &str) -> SignupResult {
    let input = SignupInput {
        email: email.into(),
        password: PASSWORD.into(),
        display_name: "Robin Fictional".into(),
        organization_name: "Fictional Works".into(),
    };
    let context = EventContext::new(ip("192.0.2.20"), Some("Signup/1.0"), false);
    signup(db, &PasswordPolicy::default(), None, input, &context)
        .await
        .unwrap()
        .signed_in()
        .unwrap()
}

async fn sign_in(db: &Db, email: &str, from: &str, device: Option<Token>) -> LoginResult {
    let input = LoginInput {
        email: email.into(),
        password: PASSWORD.into(),
        ip: ip(from),
        user_agent: Some(format!("Browser/{}", "x".repeat(250))),
        device,
    };
    login(db, None, input).await.unwrap().signed_in().unwrap()
}

type Meta = (Option<String>, Option<String>, Option<Vec<u8>>);

async fn meta(db: &Db, token: &Token) -> Meta {
    let sql = "SELECT host(ip), user_agent, device_hash FROM sessions WHERE token_hash = $1";
    let query = sqlx::query_as(sql).bind(token.hash().to_vec());
    query.fetch_one(db.pool()).await.unwrap()
}

async fn execute(db: &Db, sql: &str, id: Uuid) {
    sqlx::query(sql).bind(id).execute(db.pool()).await.unwrap();
}

async fn kinds(db: &Db, user: UserId) -> Vec<String> {
    let page = list_events(db, user, None, Some(200)).await.unwrap();
    page.items.into_iter().map(|item| item.kind).collect()
}

fn is_stamp(text: &str) -> bool {
    text.len() == 27 && text.ends_with('Z') && text.as_bytes()[10] == b'T'
}

#[tokio::test]
async fn r2_sessions_store_where_they_were_opened() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let signed_up = meta(db, &ann.session.token).await;
    let expected = (Some("192.0.2.20".into()), Some("Signup/1.0".into()), None);
    assert_eq!(signed_up, expected);
    let first = sign_in(db, "ann@example.com", "2001:db8::9", None).await;
    let device = first.device.clone().unwrap();
    let (address, agent, hash) = meta(db, &first.session.token).await;
    assert_eq!(address.as_deref(), Some("2001:db8::9"));
    assert_eq!(agent.unwrap().chars().count(), 200);
    assert_eq!(hash, Some(device.hash().to_vec()));
    let again = sign_in(db, "ann@example.com", "198.51.100.8", Some(device.clone())).await;
    assert!(again.device.is_none());
    let (address, _, hash) = meta(db, &again.session.token).await;
    assert_eq!(address.as_deref(), Some("198.51.100.8"));
    assert_eq!(hash, Some(device.hash().to_vec()));
    let stranger = Token::generate();
    let fresh = sign_in(
        db,
        "ann@example.com",
        "198.51.100.9",
        Some(stranger.clone()),
    )
    .await;
    let issued = fresh.device.unwrap();
    assert_ne!(issued, stranger);
    let (_, _, hash) = meta(db, &fresh.session.token).await;
    assert_eq!(hash, Some(issued.hash().to_vec()));
    let before = meta(db, &again.session.token).await;
    let rotated = rotate(db, &again.session.token).await.unwrap();
    assert_eq!(meta(db, &rotated.token).await, before);
    let made = create_session(db, ann.user_id, None, &ctx(), Some([7; 32])).await;
    let made = meta(db, &made.unwrap().token).await;
    let expected = (
        Some("203.0.113.5".into()),
        Some("Fictional/3.0".into()),
        Some(vec![7; 32]),
    );
    assert_eq!(made, expected);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn sessions_are_listed_newest_first_without_expired_ones() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    let current = sign_in(db, "ann@example.com", "198.51.100.1", None).await;
    let older = sign_in(db, "ann@example.com", "198.51.100.2", None).await;
    let expired = sign_in(db, "ann@example.com", "198.51.100.3", None).await;
    let idle = sign_in(db, "ann@example.com", "198.51.100.4", None).await;
    let set = |sql: &'static str, token: Token| async move {
        let query = sqlx::query(sql).bind(token.hash().to_vec());
        query.execute(db.pool()).await.unwrap();
    };
    let ago = "UPDATE sessions SET last_seen_at = now() - interval '2 hours' WHERE token_hash = $1";
    set(ago, older.session.token.clone()).await;
    let ago = "UPDATE sessions SET last_seen_at = now() - interval '1 hour' WHERE token_hash = $1";
    set(ago, ann.session.token.clone()).await;
    let gone = "UPDATE sessions SET expires_at = now() - interval '1 second' WHERE token_hash = $1";
    set(gone, expired.session.token.clone()).await;
    let quiet =
        "UPDATE sessions SET last_seen_at = now() - interval '8 days' WHERE token_hash = $1";
    set(quiet, idle.session.token.clone()).await;
    let items = list_sessions(db, ann.user_id, &current.session.token)
        .await
        .unwrap();
    let ips: Vec<_> = items.iter().map(|item| item.ip.clone().unwrap()).collect();
    assert_eq!(ips, vec!["198.51.100.1", "192.0.2.20", "198.51.100.2"]);
    let flags: Vec<_> = items.iter().map(|item| item.current).collect();
    assert_eq!(flags, vec![true, false, false]);
    assert_eq!(items[1].user_agent.as_deref(), Some("Signup/1.0"));
    assert_eq!(items[0].user_agent.as_ref().unwrap().len(), 200);
    for item in &items {
        assert!(is_stamp(&item.created_at), "{}", item.created_at);
        assert!(is_stamp(&item.last_seen_at), "{}", item.last_seen_at);
        assert!(is_stamp(&item.expires_at), "{}", item.expires_at);
        assert!(item.expires_at > item.last_seen_at);
    }
    let sql = "SELECT id FROM sessions WHERE token_hash = $1";
    let query = sqlx::query_scalar(sql).bind(current.session.token.hash().to_vec());
    let id: Uuid = query.fetch_one(db.pool()).await.unwrap();
    assert_eq!(items[0].id, id);
    let theirs = list_sessions(db, bob.user_id, &bob.session.token).await;
    assert_eq!(theirs.unwrap().len(), 1);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn sessions_are_revoked_by_id_only_for_their_owner() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    let other = sign_in(db, "ann@example.com", "198.51.100.1", None).await;
    let current = &ann.session.token;
    let items = list_sessions(db, ann.user_id, current).await.unwrap();
    let mine = items.iter().find(|item| !item.current).unwrap().id;
    let own = items.iter().find(|item| item.current).unwrap().id;
    let bobs = list_sessions(db, bob.user_id, &bob.session.token).await;
    let bobs = bobs.unwrap()[0].id;
    let foreign = revoke_session_by_id(db, ann.user_id, current, bobs, &ctx()).await;
    assert_eq!(foreign, Err(AppError::NotFound));
    let unknown = revoke_session_by_id(db, ann.user_id, current, Uuid::new_v4(), &ctx()).await;
    assert_eq!(unknown, Err(AppError::NotFound));
    let itself = revoke_session_by_id(db, ann.user_id, current, own, &ctx()).await;
    let conflict = AppError::Conflict {
        code: SESSION_IS_CURRENT,
        message: "Sign out to end the current session".into(),
    };
    assert_eq!(itself, Err(conflict));
    assert!(
        !kinds(db, ann.user_id)
            .await
            .contains(&"session_revoked".into())
    );
    revoke_session_by_id(db, ann.user_id, current, mine, &ctx())
        .await
        .unwrap();
    assert_eq!(resolve_session(db, &other.session.token).await, Ok(None));
    assert!(resolve_session(db, current).await.unwrap().is_some());
    assert!(
        resolve_session(db, &bob.session.token)
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(kinds(db, ann.user_id).await[0], "session_revoked");
    let page = list_events(db, ann.user_id, None, Some(1)).await.unwrap();
    let event = &page.items[0];
    assert_eq!(event.ip.as_deref(), Some("203.0.113.5"));
    assert_eq!(event.user_agent.as_deref(), Some("Fictional/3.0"));
    assert!(!event.device);
    assert!(is_stamp(&event.created_at));
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn other_sessions_are_revoked_and_counted() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    let first = sign_in(db, "ann@example.com", "198.51.100.1", None).await;
    let second = sign_in(db, "ann@example.com", "198.51.100.2", None).await;
    let current = &ann.session.token;
    let revoked = revoke_other_sessions(db, ann.user_id, current, &ctx()).await;
    assert_eq!(revoked, Ok(2));
    for token in [&first.session.token, &second.session.token] {
        assert_eq!(resolve_session(db, token).await, Ok(None));
    }
    assert!(resolve_session(db, current).await.unwrap().is_some());
    assert!(
        resolve_session(db, &bob.session.token)
            .await
            .unwrap()
            .is_some()
    );
    let none = revoke_other_sessions(db, ann.user_id, current, &ctx()).await;
    assert_eq!(none, Ok(0));
    let kinds = kinds(db, ann.user_id).await;
    assert_eq!(kinds[..2], ["sessions_revoked", "sessions_revoked"]);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn devices_are_listed_and_revoked_without_ending_sessions() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    let first = sign_in(db, "ann@example.com", "198.51.100.1", None).await;
    let second = sign_in(db, "ann@example.com", "198.51.100.2", None).await;
    let third = sign_in(db, "ann@example.com", "198.51.100.3", None).await;
    let bobs = sign_in(db, "bob@example.com", "198.51.100.4", None).await;
    let (one, two) = (first.device.unwrap(), second.device.unwrap());
    let three = third.device.unwrap();
    let touch = "UPDATE trusted_devices SET last_used_at = now() + interval '1 minute' \
                 WHERE token_hash = $1";
    sqlx::query(touch)
        .bind(one.hash().to_vec())
        .execute(db.pool())
        .await
        .unwrap();
    let old = "UPDATE trusted_devices SET expires_at = now() - interval '1 second' \
               WHERE token_hash = $1";
    sqlx::query(old)
        .bind(three.hash().to_vec())
        .execute(db.pool())
        .await
        .unwrap();
    let items = list_devices(db, ann.user_id, Some(two.hash()))
        .await
        .unwrap();
    let flags: Vec<_> = items.iter().map(|item| item.current).collect();
    assert_eq!(flags, vec![false, true]);
    for item in &items {
        assert!(is_stamp(&item.created_at) && is_stamp(&item.last_used_at));
        assert!(is_stamp(&item.expires_at) && item.expires_at > item.last_used_at);
    }
    let unmarked = list_devices(db, ann.user_id, None).await.unwrap();
    assert!(unmarked.iter().all(|item| !item.current));
    assert_eq!(unmarked.len(), 2);
    let sql = "SELECT id FROM trusted_devices WHERE token_hash = $1";
    let query = sqlx::query_scalar(sql).bind(one.hash().to_vec());
    let one_id: Uuid = query.fetch_one(db.pool()).await.unwrap();
    assert_eq!(items[0].id, one_id);
    let bob_items = list_devices(db, bob.user_id, None).await.unwrap();
    assert_eq!(bob_items.len(), 1);
    let foreign = revoke_device(db, ann.user_id, bob_items[0].id, &ctx()).await;
    assert_eq!(foreign, Err(AppError::NotFound));
    let unknown = revoke_device(db, ann.user_id, Uuid::new_v4(), &ctx()).await;
    assert_eq!(unknown, Err(AppError::NotFound));
    assert!(
        !kinds(db, ann.user_id)
            .await
            .contains(&"device_revoked".into())
    );
    revoke_device(db, ann.user_id, one_id, &ctx())
        .await
        .unwrap();
    let left = list_devices(db, ann.user_id, None).await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, items[1].id);
    assert!(
        resolve_session(db, &first.session.token)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        resolve_session(db, &bobs.session.token)
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(list_devices(db, bob.user_id, None).await.unwrap().len(), 1);
    assert_eq!(kinds(db, ann.user_id).await[0], "device_revoked");
    test.drop_db().await.unwrap();
}

#[test]
fn event_limits_are_clamped() {
    assert_eq!((DEFAULT_EVENT_LIMIT, MAX_EVENT_LIMIT), (50, 200));
    assert_eq!(event_limit(None), 50);
    assert_eq!(event_limit(Some(0)), 1);
    assert_eq!(event_limit(Some(-3)), 1);
    assert_eq!(event_limit(Some(1)), 1);
    assert_eq!(event_limit(Some(200)), 200);
    assert_eq!(event_limit(Some(201)), 200);
}

#[tokio::test]
async fn events_are_paged_newest_first_per_user() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    let fill = "INSERT INTO auth_events (user_id, kind, ip, device) \
                SELECT $1, 'logout', '192.0.2.1', true FROM generate_series(1, 60)";
    execute(db, fill, ann.user_id.as_uuid()).await;
    execute(db, fill, bob.user_id.as_uuid()).await;
    let page = list_events(db, ann.user_id, None, None).await.unwrap();
    assert_eq!(page.items.len(), 50);
    let ids: Vec<i64> = page.items.iter().map(|item| item.id).collect();
    assert!(ids.windows(2).all(|pair| pair[0] > pair[1]));
    assert_eq!(page.next_before_id, Some(ids[49]));
    let item = &page.items[0];
    assert_eq!((item.kind.as_str(), item.device), ("logout", true));
    assert_eq!(
        (item.ip.as_deref(), item.user_agent.as_deref()),
        (Some("192.0.2.1"), None)
    );
    let rest = list_events(db, ann.user_id, page.next_before_id, None).await;
    let rest = rest.unwrap();
    assert_eq!(rest.items.len(), 10);
    assert!(rest.items[0].id < ids[49]);
    assert_eq!(rest.next_before_id, None);
    let exact = list_events(db, ann.user_id, None, Some(60)).await.unwrap();
    assert_eq!((exact.items.len(), exact.next_before_id), (60, None));
    let one = list_events(db, ann.user_id, None, Some(0)).await.unwrap();
    assert_eq!((one.items.len(), one.next_before_id), (1, Some(ids[0])));
    let many = list_events(db, ann.user_id, None, Some(1000))
        .await
        .unwrap();
    assert_eq!(many.items.len(), 60);
    let theirs: Vec<i64> = list_events(db, bob.user_id, None, Some(200))
        .await
        .unwrap()
        .items
        .iter()
        .map(|item| item.id)
        .collect();
    assert_eq!(theirs.len(), 60);
    assert!(theirs.iter().all(|id| !ids.contains(id)));
    let fill = "INSERT INTO auth_events (user_id, kind) \
                SELECT $1, 'logout' FROM generate_series(1, 150)";
    execute(db, fill, ann.user_id.as_uuid()).await;
    let capped = list_events(db, ann.user_id, None, Some(1000))
        .await
        .unwrap();
    assert_eq!(capped.items.len(), 200);
    assert!(capped.next_before_id.is_some());
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn the_request_context_marks_only_owned_devices() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    let device = sign_in(db, "ann@example.com", "198.51.100.1", None).await;
    let device = device.device.unwrap();
    let address = ip("203.0.113.9");
    let long = "y".repeat(300);
    let owned = request_context(db, ann.user_id, address, Some(long.as_str()), Some(&device)).await;
    let expected = EventContext::new(address, Some(long.as_str()), true);
    assert_eq!(owned, Ok(expected));
    let foreign = request_context(db, bob.user_id, address, None, Some(&device)).await;
    assert_eq!(foreign, Ok(EventContext::new(address, None, false)));
    let without = request_context(db, ann.user_id, address, None, None).await;
    assert_eq!(without, Ok(EventContext::new(address, None, false)));
    test.drop_db().await.unwrap();
}
