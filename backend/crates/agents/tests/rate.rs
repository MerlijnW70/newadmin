#![cfg(test)]

use std::time::Duration;

use agents::{
    CreateGrant, RATE_RETENTION_HOURS, RATE_WINDOW_SECS, RateDecision, hit, hit_at, prune_rate,
};
use commands::execute;
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, MembershipRole as R, TenantId, UserId};
use sqlx::types::Uuid;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(30);
const ALLOWED: RateDecision = RateDecision::Allowed;

fn limited(retry_after: u64) -> RateDecision {
    RateDecision::Limited { retry_after }
}

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Fictional', 'fictional') \
                   RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) \
                   VALUES ('agent.owner@example.com', 'Agent Owner') RETURNING id";
        let user: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO memberships (organization_id, user_id, role) \
                   VALUES ($1, $2, 'owner')";
        sqlx::query(sql)
            .bind(org)
            .bind(user)
            .execute(pool)
            .await
            .unwrap();
        World {
            test_db,
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn grant(&self) -> Uuid {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        let input = CreateGrant {
            name: "Fictional agent".into(),
            scopes: vec!["tools:read".into()],
            tool_allowlist: None,
            expires_in_days: 30,
        };
        let created = execute(self.db(), actor, self.org, R::Owner, input).await;
        created.unwrap().grant.id
    }

    async fn at(&self, grant: Uuid, limit: u32, at: &str) -> RateDecision {
        hit_at(self.db(), grant, limit, at).await.unwrap()
    }

    async fn windows(&self) -> Vec<(Uuid, String, i32)> {
        let sql = "SELECT grant_id, to_char(window_start AT TIME ZONE 'UTC', \
                   'YYYY-MM-DD HH24:MI:SS.US'), count FROM agent_rate \
                   ORDER BY window_start, grant_id";
        sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }

    async fn ago(&self, hours: i32) -> String {
        let sql = "SELECT to_char((now() - make_interval(hours => $1)) AT TIME ZONE 'UTC', \
                   'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')";
        let row = sqlx::query_scalar(sql)
            .bind(hours)
            .fetch_one(self.db().pool());
        row.await.unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn bucket(grant: Uuid, second: &str, count: i32) -> (Uuid, String, i32) {
    (grant, format!("2026-03-04 {second}.000000"), count)
}

#[tokio::test]
async fn r3_the_limit_is_reached_exactly() {
    let w = World::new().await;
    let grant = w.grant().await;
    let at = "2026-03-04T05:06:10Z";
    assert_eq!(w.at(grant, 1, at).await, ALLOWED);
    assert_eq!(w.at(grant, 1, at).await, limited(60));
    let other = w.grant().await;
    for _ in 0..3 {
        assert_eq!(w.at(other, 3, at).await, ALLOWED);
    }
    assert_eq!(w.at(other, 3, at).await, limited(60));
    assert_eq!(w.at(other, 4, at).await, limited(60));
    assert_eq!(w.at(other, 6, at).await, ALLOWED);
    w.drop().await;
}

#[tokio::test]
async fn r3_a_minute_boundary_stays_inside_one_window() {
    let w = World::new().await;
    let grant = w.grant().await;
    assert_eq!(w.at(grant, 2, "2026-03-04T05:06:59.5Z").await, ALLOWED);
    assert_eq!(w.at(grant, 2, "2026-03-04T05:07:00.2Z").await, ALLOWED);
    assert_eq!(w.at(grant, 2, "2026-03-04T05:07:00.4Z").await, limited(59));
    let expected = vec![bucket(grant, "05:06:59", 1), bucket(grant, "05:07:00", 2)];
    assert_eq!(w.windows().await, expected);
    w.drop().await;
}

#[tokio::test]
async fn r3_retry_after_is_the_seconds_until_the_oldest_bucket_leaves() {
    let w = World::new().await;
    let grant = w.grant().await;
    let cases = [
        ("2026-03-04T05:06:00Z", 60),
        ("2026-03-04T05:06:00.4Z", 60),
        ("2026-03-04T05:06:01Z", 59),
        ("2026-03-04T05:06:30.5Z", 30),
        ("2026-03-04T05:06:58.9Z", 2),
        ("2026-03-04T05:06:59Z", 1),
        ("2026-03-04T05:06:59.999Z", 1),
    ];
    assert_eq!(w.at(grant, 1, cases[0].0).await, ALLOWED);
    for (at, seconds) in cases {
        assert_eq!(w.at(grant, 1, at).await, limited(seconds), "{at}");
    }
    assert_eq!(RATE_WINDOW_SECS, 60);
    w.drop().await;
}

#[tokio::test]
async fn r3_retry_after_follows_the_oldest_bucket_as_the_window_slides() {
    let w = World::new().await;
    let grant = w.grant().await;
    assert_eq!(w.at(grant, 2, "2026-03-04T05:06:10Z").await, ALLOWED);
    assert_eq!(w.at(grant, 2, "2026-03-04T05:06:30Z").await, ALLOWED);
    assert_eq!(w.at(grant, 2, "2026-03-04T05:06:40.5Z").await, limited(30));
    assert_eq!(w.at(grant, 2, "2026-03-04T05:07:10Z").await, limited(20));
    assert_eq!(w.at(grant, 2, "2026-03-04T05:07:30Z").await, limited(10));
    w.drop().await;
}

#[tokio::test]
async fn r3_calls_sixty_seconds_apart_are_allowed_again() {
    let w = World::new().await;
    let grant = w.grant().await;
    assert_eq!(w.at(grant, 1, "2026-03-04T05:06:10Z").await, ALLOWED);
    assert_eq!(w.at(grant, 1, "2026-03-04T05:07:10Z").await, ALLOWED);
    let other = w.grant().await;
    assert_eq!(w.at(other, 1, "2026-03-04T05:06:10Z").await, ALLOWED);
    assert_eq!(w.at(other, 1, "2026-03-04T05:07:09.999Z").await, limited(1));
    assert_eq!(w.at(other, 1, "2026-03-04T05:08:30Z").await, ALLOWED);
    w.drop().await;
}

#[tokio::test]
async fn e1_a_backward_clock_step_still_counts_newer_buckets() {
    let w = World::new().await;
    let grant = w.grant().await;
    assert_eq!(w.at(grant, 2, "2026-03-04T05:06:30Z").await, ALLOWED);
    assert_eq!(w.at(grant, 2, "2026-03-04T05:06:31Z").await, ALLOWED);
    assert_eq!(w.at(grant, 2, "2026-03-04T05:06:20.5Z").await, limited(60));
    assert_eq!(w.at(grant, 2, "2026-03-04T05:05:45Z").await, limited(60));
    assert_eq!(w.at(grant, 3, "2026-03-04T05:05:30Z").await, limited(60));
    let expected = vec![
        bucket(grant, "05:05:30", 1),
        bucket(grant, "05:05:45", 1),
        bucket(grant, "05:06:20", 1),
        bucket(grant, "05:06:30", 1),
        bucket(grant, "05:06:31", 1),
    ];
    assert_eq!(w.windows().await, expected);
    w.drop().await;
}

#[tokio::test]
async fn r3_a_different_grant_has_its_own_count() {
    let w = World::new().await;
    let first = w.grant().await;
    let second = w.grant().await;
    let at = "2026-03-04T05:06:20Z";
    assert_eq!(w.at(first, 1, at).await, ALLOWED);
    assert_eq!(w.at(first, 1, at).await, limited(60));
    assert_eq!(w.at(second, 1, at).await, ALLOWED);
    assert_eq!(w.at(second, 1, at).await, limited(60));
    let mut expected = vec![bucket(first, "05:06:20", 2), bucket(second, "05:06:20", 2)];
    expected.sort();
    assert_eq!(w.windows().await, expected);
    w.drop().await;
}

#[tokio::test]
async fn r3_the_current_window_uses_the_database_clock() {
    let w = World::new().await;
    let grant = w.grant().await;
    assert_eq!(hit(w.db(), grant, 1).await.unwrap(), ALLOWED);
    let RateDecision::Limited { retry_after } = hit(w.db(), grant, 1).await.unwrap() else {
        unreachable!("the second call must be limited");
    };
    assert!((1..=60).contains(&retry_after), "{retry_after}");
    let current: i64 = sqlx::query_scalar(
        "SELECT sum(count)::bigint FROM agent_rate \
         WHERE window_start > now() - interval '1 minute' AND window_start <= now() \
         AND window_start = date_trunc('second', window_start)",
    )
    .fetch_one(w.db().pool())
    .await
    .unwrap();
    assert_eq!(current, 2);
    w.drop().await;
}

#[tokio::test]
async fn r3_the_advisory_lock_counts_concurrent_calls_exactly() {
    let w = World::new().await;
    let grant = w.grant().await;
    let minutes = [10, 12, 14, 16, 18];
    for minute in minutes {
        let calls: Vec<_> = (20..30)
            .map(|second| {
                let db = w.db().clone();
                let at = format!("2026-03-04T05:{minute}:{second}Z");
                let call = async move { hit_at(&db, grant, 9, &at).await.unwrap() };
                (second, tokio::spawn(call))
            })
            .collect();
        let mut allowed = 0;
        let mut refused = Vec::new();
        for (second, call) in calls {
            match timeout(WAIT, call).await.unwrap().unwrap() {
                RateDecision::Allowed => allowed += 1,
                RateDecision::Limited { retry_after } => refused.push((second, retry_after)),
            }
        }
        assert_eq!(allowed, 9, "05:{minute}");
        assert_eq!(refused.len(), 1, "05:{minute}");
        let (second, retry_after) = refused[0];
        assert_eq!(retry_after, 80 - second, "05:{minute}");
    }
    let expected: Vec<_> = minutes
        .iter()
        .flat_map(|minute| (20..30).map(move |second| (minute, second)))
        .map(|(minute, second)| bucket(grant, &format!("05:{minute}:{second}"), 1))
        .collect();
    assert_eq!(w.windows().await, expected);
    w.drop().await;
}

#[tokio::test]
async fn r3_pruning_deletes_windows_older_than_a_day() {
    let w = World::new().await;
    let grant = w.grant().await;
    assert_eq!(RATE_RETENTION_HOURS, 24);
    let old = w.ago(25).await;
    let older = w.ago(48).await;
    let recent = w.ago(23).await;
    for at in [&old, &older, &recent] {
        w.at(grant, 10, at).await;
    }
    hit(w.db(), grant, 10).await.unwrap();
    assert_eq!(prune_rate(w.db()).await.unwrap(), 2);
    assert_eq!(w.windows().await.len(), 2);
    assert_eq!(prune_rate(w.db()).await.unwrap(), 0);
    let kept: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM agent_rate WHERE window_start >= now() - interval '1 day'",
    )
    .fetch_one(w.db().pool())
    .await
    .unwrap();
    assert_eq!(kept, 2);
    w.drop().await;
}

#[tokio::test]
async fn r3_deleting_a_grant_deletes_its_windows() {
    let w = World::new().await;
    let grant = w.grant().await;
    w.at(grant, 10, "2026-03-04T05:06:20Z").await;
    sqlx::query("DELETE FROM agent_grants WHERE id = $1")
        .bind(grant)
        .execute(w.db().pool())
        .await
        .unwrap();
    assert_eq!(w.windows().await, Vec::new());
    w.drop().await;
}
