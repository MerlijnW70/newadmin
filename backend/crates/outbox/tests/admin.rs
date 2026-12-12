#![cfg(test)]

use commands::{SubjectType, execute};
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppError, MembershipRole, TenantId, UserId};
use outbox::admin::{
    DEFAULT_LIMIT, INVALID_STATUS, MAX_LIMIT, STATUSES, check_status, clamp_limit,
    delivery_not_dead,
};
use outbox::{DELIVERY_NOT_DEAD, DeliveryEntry, RetryDelivery, list_deliveries};
use serde_json::{Value, json};
use sqlx::types::Uuid;

struct World {
    test_db: TestDb,
    tenant: TenantId,
    other: TenantId,
    user: UserId,
}

async fn organization(db: &Db, slug: &str) -> TenantId {
    let sql = "INSERT INTO organizations (name, slug) VALUES ('Fictional Co', $1) RETURNING id";
    let id = sqlx::query_scalar(sql)
        .bind(slug)
        .fetch_one(db.pool())
        .await
        .unwrap();
    TenantId::from_uuid(id)
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let tenant = organization(test_db.db(), "fictional").await;
        let other = organization(test_db.db(), "elsewhere").await;
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@example.com', 'Ann') \
                   RETURNING id";
        let user = sqlx::query_scalar(sql)
            .fetch_one(test_db.db().pool())
            .await
            .unwrap();
        World {
            test_db,
            tenant,
            other,
            user: UserId::from_uuid(user),
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn delivery(&self, tenant: TenantId, age: i32, handler: &str, status: &str) -> Uuid {
        let sql = "WITH e AS (INSERT INTO outbox_events \
                   (tenant_id, topic, subject_type, subject_id, payload, created_at, routed_at) \
                   VALUES ($1, 'document.issued', 'document', $2, '{}', \
                   now() - make_interval(mins => $3), now()) RETURNING id) \
                   INSERT INTO outbox_deliveries (event_id, handler, status, attempts, \
                   available_at, last_error, delivered_at) \
                   SELECT id, $4, $5, 2, now(), CASE WHEN $5 = 'dead' THEN 'gave up' END, \
                   CASE WHEN $5 = 'delivered' THEN now() END FROM e RETURNING event_id";
        sqlx::query_scalar(sql)
            .bind(tenant.as_uuid())
            .bind(Uuid::from_u128(9))
            .bind(age)
            .bind(handler)
            .bind(status)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    async fn retry(
        &self,
        role: MembershipRole,
        event_id: Uuid,
        handler: &str,
    ) -> Result<DeliveryEntry, AppError> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        let command = RetryDelivery {
            event_id,
            handler: handler.into(),
        };
        execute(self.db(), actor, self.tenant, role, command).await
    }

    async fn listed(&self, status: Option<&str>, limit: Option<i64>) -> Vec<(Uuid, String)> {
        let entries = list_deliveries(self.db(), self.tenant, status, limit)
            .await
            .unwrap();
        entries
            .into_iter()
            .map(|entry| (entry.event_id, entry.status))
            .collect()
    }

    async fn audit(&self) -> Vec<(String, String, Option<String>, Value)> {
        let sql = "SELECT command, outcome, error_code, input FROM audit_log ORDER BY id";
        sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

#[tokio::test]
async fn r6_lists_deliveries_per_status_newest_first() {
    let w = World::new().await;
    let dead = w.delivery(w.tenant, 30, "mail", "dead").await;
    let pending = w.delivery(w.tenant, 20, "mail", "pending").await;
    let delivered = w.delivery(w.tenant, 10, "mail", "delivered").await;
    let newest = w.delivery(w.tenant, 5, "mail", "dead").await;
    w.delivery(w.other, 1, "mail", "dead").await;
    let ids = |rows: Vec<(Uuid, String)>| rows.into_iter().map(|row| row.0).collect::<Vec<_>>();
    assert_eq!(ids(w.listed(Some("dead"), None).await), [newest, dead]);
    assert_eq!(ids(w.listed(Some("pending"), None).await), [pending]);
    assert_eq!(ids(w.listed(Some("delivered"), None).await), [delivered]);
    let all = w.listed(None, None).await;
    let statuses: Vec<&str> = all.iter().map(|row| row.1.as_str()).collect();
    assert_eq!(statuses, ["dead", "delivered", "pending", "dead"]);
    assert_eq!(ids(w.listed(None, Some(2)).await), [newest, delivered]);
    assert_eq!(ids(w.listed(None, Some(0)).await), [newest]);
    let entries = list_deliveries(w.db(), w.tenant, Some("delivered"), None)
        .await
        .unwrap();
    let entry = &entries[0];
    assert_eq!(
        (entry.handler.as_str(), entry.topic.as_str()),
        ("mail", "document.issued")
    );
    assert_eq!(entry.subject_type, Some(SubjectType::Document));
    assert_eq!(entry.subject_id, Some(Uuid::from_u128(9)));
    assert_eq!((entry.attempts, entry.last_error.as_deref()), (2, None));
    assert!(entry.delivered_at.is_some());
    assert!(entry.created_at < entry.available_at);
    let dead_entries = list_deliveries(w.db(), w.tenant, Some("dead"), None)
        .await
        .unwrap();
    assert_eq!(dead_entries[0].last_error.as_deref(), Some("gave up"));
    assert_eq!(dead_entries[0].delivered_at, None);
    w.drop().await;
}

#[tokio::test]
async fn r6_an_invalid_status_is_a_bad_request() {
    let w = World::new().await;
    let error = list_deliveries(w.db(), w.tenant, Some("failed"), None)
        .await
        .unwrap_err();
    assert_eq!((error.code(), error.status_code()), (INVALID_STATUS, 400));
    w.drop().await;
}

#[test]
fn r6_statuses_and_limits() {
    assert_eq!(STATUSES, ["pending", "delivered", "dead"]);
    for status in STATUSES {
        assert_eq!(check_status(Some(status)), Ok(Some(status)));
    }
    assert_eq!(check_status(None), Ok(None));
    assert_eq!(
        check_status(Some("Dead")).unwrap_err().code(),
        "invalid_status"
    );
    assert_eq!((DEFAULT_LIMIT, MAX_LIMIT), (50, 200));
    let cases = [
        (None, 50),
        (Some(0), 1),
        (Some(1), 1),
        (Some(200), 200),
        (Some(201), 200),
    ];
    for (limit, clamped) in cases {
        assert_eq!(clamp_limit(limit), clamped, "{limit:?}");
    }
    let conflict = delivery_not_dead();
    assert_eq!(
        (conflict.code(), conflict.status_code()),
        (DELIVERY_NOT_DEAD, 409)
    );
    assert_eq!(DELIVERY_NOT_DEAD, "delivery_not_dead");
}

#[tokio::test]
async fn r6_retry_resets_a_dead_delivery_and_is_audited() {
    let w = World::new().await;
    let id = w.delivery(w.tenant, 5, "mail", "dead").await;
    let entry = w.retry(MembershipRole::Owner, id, "mail").await.unwrap();
    assert_eq!((entry.status.as_str(), entry.attempts), ("pending", 0));
    assert_eq!(entry.last_error, None);
    let sql = "SELECT d.available_at = a.created_at \
               FROM outbox_deliveries d, audit_log a WHERE a.command = 'outbox.retry_delivery'";
    let due: bool = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert!(due);
    let input = json!({ "event_id": id, "handler": "mail" });
    let output = serde_json::to_value(&entry).unwrap();
    let recorded = json!({ "input": input, "output": output });
    let ok = ("outbox.retry_delivery".into(), "ok".into(), None, recorded);
    assert_eq!(w.audit().await, [ok]);
    w.drop().await;
}

#[tokio::test]
async fn r6_retry_of_a_delivery_that_is_not_dead_is_a_conflict() {
    let w = World::new().await;
    for status in ["pending", "delivered"] {
        let id = w.delivery(w.tenant, 5, "mail", status).await;
        let error = w
            .retry(MembershipRole::Owner, id, "mail")
            .await
            .unwrap_err();
        assert_eq!(error, delivery_not_dead());
        assert_eq!(
            w.listed(Some(status), None).await,
            [(id, status.to_string())]
        );
    }
    w.drop().await;
}

#[tokio::test]
async fn r6_retry_needs_org_manage() {
    let w = World::new().await;
    let id = w.delivery(w.tenant, 5, "mail", "dead").await;
    let error = w
        .retry(MembershipRole::Member, id, "mail")
        .await
        .unwrap_err();
    assert_eq!(error.code(), "permission_denied");
    assert_eq!(w.listed(Some("dead"), None).await.len(), 1);
    w.drop().await;
}

#[tokio::test]
async fn r6_tenants_see_and_retry_only_their_own_deliveries() {
    let w = World::new().await;
    let foreign = w.delivery(w.other, 5, "mail", "dead").await;
    assert!(w.listed(None, None).await.is_empty());
    let error = w
        .retry(MembershipRole::Owner, foreign, "mail")
        .await
        .unwrap_err();
    assert_eq!(error, AppError::NotFound);
    let unknown = w
        .retry(MembershipRole::Owner, foreign, "sms")
        .await
        .unwrap_err();
    assert_eq!(unknown, AppError::NotFound);
    let still: String = sqlx::query_scalar("SELECT status FROM outbox_deliveries")
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(still, "dead");
    let mut tx = w.db().tenant_tx(w.other).await.unwrap();
    let delivered = sqlx::query("UPDATE outbox_deliveries SET status = 'delivered'")
        .execute(tx.conn())
        .await;
    assert!(delivered.is_err());
    tx.rollback().await.unwrap();
    w.drop().await;
}
