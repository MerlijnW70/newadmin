#![cfg(test)]

use db::TestDb;
use documents::{DocumentKind, DocumentRelation, DocumentStatus};
use sqlx::types::Uuid;

const KIND_STATUS_CHECK: &str = "documents_kind_status_check";

struct World {
    test_db: TestDb,
    org: Uuid,
    client: Uuid,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('kinds', 'kinds') RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name) \
                   VALUES ($1, 'company', 'Fictional Buyer BV') RETURNING id";
        let client = sqlx::query_scalar(sql).bind(org).fetch_one(pool).await;
        World {
            org,
            client: client.unwrap(),
            test_db,
        }
    }

    async fn invoice(&self) -> Uuid {
        let sql = "INSERT INTO documents (organization_id, kind, status, client_id, locale) \
                   VALUES ($1, $2, $3, $4, 'nl') RETURNING id";
        sqlx::query_scalar(sql)
            .bind(self.org)
            .bind(DocumentKind::Invoice.as_str())
            .bind(DocumentStatus::Draft.as_str())
            .bind(self.client)
            .fetch_one(self.test_db.db().pool())
            .await
            .unwrap()
    }

    async fn insert(
        &self,
        kind: DocumentKind,
        status: DocumentStatus,
        number: String,
    ) -> Result<(), String> {
        let related = match kind {
            DocumentKind::CreditNote => Some(self.invoice().await),
            DocumentKind::Quote | DocumentKind::Invoice => None,
        };
        let relation = related.map(|_| DocumentRelation::Credits.as_str());
        let finished = status != DocumentStatus::Draft;
        let sql = "INSERT INTO documents (organization_id, kind, status, client_id, locale, \
                   number, issue_date, seller, buyer, frozen_totals, related_document_id, \
                   relation) VALUES ($1, $2, $3, $4, 'nl', $5, \
                   CASE WHEN $6 THEN DATE '2026-03-01' END, \
                   CASE WHEN $6 THEN '{}'::jsonb END, CASE WHEN $6 THEN '{}'::jsonb END, \
                   CASE WHEN $6 THEN '{}'::jsonb END, $7, $8)";
        let done = sqlx::query(sql)
            .bind(self.org)
            .bind(kind.as_str())
            .bind(status.as_str())
            .bind(self.client)
            .bind(finished.then_some(number))
            .bind(finished)
            .bind(related)
            .bind(relation)
            .execute(self.test_db.db().pool())
            .await;
        done.map(|_| ()).map_err(|error| {
            let found = error.as_database_error().unwrap();
            found.constraint().unwrap_or_default().to_string()
        })
    }
}

#[tokio::test]
async fn r4_every_kind_and_status_pair_is_stored_exactly_when_the_kind_allows_it() {
    let w = World::new().await;
    let mut accepted = Vec::new();
    for (k, kind) in DocumentKind::ALL.iter().copied().enumerate() {
        for (s, status) in DocumentStatus::ALL.iter().copied().enumerate() {
            let number = format!("K-{k}-{s}");
            let stored = w.insert(kind, status, number).await;
            let allowed = kind.statuses().contains(&status);
            match stored {
                Ok(()) => accepted.push((kind, status)),
                Err(constraint) => assert_eq!(constraint, KIND_STATUS_CHECK, "{kind:?} {status:?}"),
            }
            assert_eq!(
                accepted.last() == Some(&(kind, status)),
                allowed,
                "{kind:?} {status:?}"
            );
        }
    }
    use DocumentKind::{CreditNote, Invoice, Quote};
    use DocumentStatus::{Accepted, Declined, Draft, Imported, Issued, Sent};
    let expected = [
        (Quote, Draft),
        (Quote, Sent),
        (Quote, Accepted),
        (Quote, Declined),
        (Quote, Imported),
        (Invoice, Draft),
        (Invoice, Issued),
        (Invoice, Imported),
        (CreditNote, Draft),
        (CreditNote, Issued),
        (CreditNote, Imported),
    ];
    assert_eq!(accepted, expected);
    w.test_db.drop_db().await.unwrap();
}
