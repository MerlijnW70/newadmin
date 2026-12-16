#![cfg(test)]

use commands::audit::list_recent;
use commands::execute;
use db::{Db, TestDb};
use documents::{CreateDocument, DocumentQuery, HeaderInput, list_documents};
use kernel::{Actor, ActorKind, MembershipRole as R, TenantId, UserId};
use sqlx::types::Uuid;

const STEP_BACK: &str = "UPDATE documents SET created_at = \
     (SELECT created_at FROM documents WHERE id = $1) - interval '1 hour' WHERE id = $2";
const APPEND_EARLIER_AUDIT: &str = "INSERT INTO audit_log (organization_id, actor_user_id, \
     actor_kind, command, outcome, input, created_at) SELECT organization_id, actor_user_id, \
     actor_kind, command, outcome, input, \
     (SELECT created_at FROM audit_log WHERE id = $1) - interval '1 hour' \
     FROM audit_log WHERE id = $2 RETURNING id";

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
    client: Uuid,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Order', 'order') RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) \
                   VALUES ('order@example.com', 'Order') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name, document_locale) \
                   VALUES ($1, 'company', 'Fictional Client', 'en') RETURNING id";
        let client = sqlx::query_scalar(sql).bind(org).fetch_one(pool).await;
        World {
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
            client: client.unwrap(),
            test_db,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn create(&self) -> Uuid {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        let header = HeaderInput {
            client_id: self.client,
            locale: None,
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
            subject: None,
            intro: None,
        };
        let cmd = CreateDocument {
            kind: "invoice".into(),
            header,
        };
        execute(self.db(), actor, self.org, R::Owner, cmd)
            .await
            .unwrap()
            .id
    }

    async fn step_back<T>(&self, sql: &str, first: T, second: T)
    where
        T: for<'q> sqlx::Encode<'q, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send,
    {
        let query = sqlx::query(sql).bind(first).bind(second);
        let done = query.execute(self.db().pool()).await.unwrap();
        assert_eq!(done.rows_affected(), 1);
    }

    async fn page(&self, cursor: Option<String>) -> (Vec<Uuid>, Option<String>) {
        let query = DocumentQuery {
            cursor,
            limit: Some(1),
            ..DocumentQuery::default()
        };
        let page = list_documents(self.db(), self.org, query).await.unwrap();
        let ids = page.documents.iter().map(|d| d.id).collect();
        (ids, page.next_cursor)
    }
}

async fn created_at(db: &Db, table: &str, id: String) -> String {
    let sql = format!("SELECT created_at::text FROM {table} WHERE id::text = $1");
    sqlx::query_scalar(&sql)
        .bind(id)
        .fetch_one(db.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn e2_documents_keep_insertion_order_when_the_clock_steps_back() {
    let w = World::new().await;
    let first = w.create().await;
    let second = w.create().await;
    w.step_back(STEP_BACK, first, second).await;
    let earlier = created_at(w.db(), "documents", second.to_string()).await;
    assert!(earlier < created_at(w.db(), "documents", first.to_string()).await);
    let page = list_documents(w.db(), w.org, DocumentQuery::default());
    let listed: Vec<Uuid> = page.await.unwrap().documents.iter().map(|d| d.id).collect();
    assert_eq!(listed, [second, first]);
    let (ids, cursor) = w.page(None).await;
    assert_eq!(ids, [second]);
    assert!(cursor.is_some());
    let (ids, cursor) = w.page(cursor).await;
    assert_eq!(ids, [first]);
    assert_eq!(cursor, None);
    w.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_audit_log_keeps_insertion_order_when_the_clock_steps_back() {
    let w = World::new().await;
    w.create().await;
    w.create().await;
    let entries = list_recent(w.db(), w.org, 50).await.unwrap();
    let ids: Vec<i64> = entries.iter().map(|e| e.id).collect();
    assert_eq!(ids.len(), 2);
    let (second, first) = (ids[0], ids[1]);
    assert!(second > first);
    let query = sqlx::query_scalar(APPEND_EARLIER_AUDIT)
        .bind(first)
        .bind(second);
    let third: i64 = query.fetch_one(w.db().pool()).await.unwrap();
    assert!(third > second);
    let earlier = created_at(w.db(), "audit_log", third.to_string()).await;
    assert!(earlier < created_at(w.db(), "audit_log", first.to_string()).await);
    let entries = list_recent(w.db(), w.org, 50).await.unwrap();
    let listed: Vec<i64> = entries.iter().map(|e| e.id).collect();
    assert_eq!(listed, [third, second, first]);
    let newest = list_recent(w.db(), w.org, 1).await.unwrap();
    assert_eq!(newest.iter().map(|e| e.id).collect::<Vec<_>>(), [third]);
    w.test_db.drop_db().await.unwrap();
}
