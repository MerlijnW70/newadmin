#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{
    CreateDocument, Document, DocumentQuery, HeaderInput, get_document, list_documents,
};
use kernel::{Actor, ActorKind, AppResult, Locale, MembershipRole as R, TenantId, UserId};
use sqlx::types::Uuid;

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
        let org = sqlx::query_scalar(sql).bind("alpha").fetch_one(pool).await;
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            org: TenantId::from_uuid(org.unwrap()),
            user: UserId::from_uuid(user),
            test_db,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn client(&self, name: &str, locale: &str) -> Uuid {
        let sql = "INSERT INTO clients (organization_id, kind, name, document_locale) \
                   VALUES ($1, 'company', $2, $3) RETURNING id";
        let query = sqlx::query_scalar(sql).bind(self.org.as_uuid()).bind(name);
        query
            .bind(locale)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, self.org, R::Owner, cmd).await
    }

    async fn create(&self, kind: &str, header: HeaderInput) -> Document {
        let kind = kind.into();
        self.run(CreateDocument { kind, header }).await.unwrap()
    }

    async fn list(&self, org: TenantId, query: DocumentQuery) -> AppResult<Vec<Uuid>> {
        let page = list_documents(self.db(), org, query).await?;
        Ok(page.documents.into_iter().map(|d| d.id).collect())
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn header(client_id: Uuid) -> HeaderInput {
    HeaderInput {
        client_id,
        locale: None,
        discount_basis_points: None,
        notes: None,
        buyer_reference: None,
    }
}

const TIE_SQL: &str = "UPDATE documents SET created_at = timestamptz '2026-01-01 00:00:00+00'";
const REVERSE_SQL: &str = "UPDATE documents d SET created_at = \
     timestamptz '2026-01-01 00:00:00+00' + make_interval(hours => r.n::int) \
     FROM (SELECT id, row_number() OVER (ORDER BY id DESC) AS n FROM documents) r \
     WHERE d.id = r.id";

async fn newest_first(w: &World, ids: &[Uuid]) -> Vec<Uuid> {
    let mut keyed = Vec::new();
    for id in ids {
        let document = get_document(w.db(), w.org, *id).await.unwrap();
        keyed.push((document.created_at, document.id));
    }
    keyed.sort_by(|a, b| b.cmp(a));
    keyed.into_iter().map(|(_, id)| id).collect()
}

fn filter(kind: Option<&str>, client_id: Option<Uuid>, cursor: Option<String>) -> DocumentQuery {
    DocumentQuery {
        kind: kind.map(str::to_string),
        client_id,
        cursor,
        limit: None,
    }
}

async fn list_in_order(stamps: Option<&str>) -> (Vec<Uuid>, Vec<Uuid>) {
    let w = World::new().await;
    let acme = w.client("Acme", "nl").await;
    let bakker = w.client("Bakker", "en").await;
    let mut created = Vec::new();
    let mut invoices = Vec::new();
    for index in 0..7 {
        let kind = ["invoice", "quote", "quote"][index % 3];
        let client = if kind == "invoice" { bakker } else { acme };
        let id = w.create(kind, header(client)).await.id;
        created.push(id);
        invoices.extend((kind == "invoice").then_some(id));
    }
    if let Some(sql) = stamps {
        let done = sqlx::query(sql).execute(w.db().pool()).await.unwrap();
        assert_eq!(done.rows_affected(), 7);
    }
    let expected = newest_first(&w, &created).await;
    let (mut seen, mut sizes, mut cursor) = (Vec::new(), Vec::new(), None);
    loop {
        let mut query = filter(None, None, cursor);
        query.limit = Some(3);
        let page = list_documents(w.db(), w.org, query).await.unwrap();
        sizes.push(page.documents.len());
        seen.extend(page.documents.iter().map(|d| d.id));
        let Some(next) = page.next_cursor else { break };
        cursor = Some(next);
    }
    assert_eq!(sizes, [3, 3, 1]);
    assert_eq!(seen, expected);
    let page = list_documents(w.db(), w.org, DocumentQuery::default());
    let page = page.await.unwrap();
    let first = &page.documents[0];
    assert_eq!(first.id, expected[0]);
    let (kind, name, client, locale) = if invoices.contains(&first.id) {
        ("invoice", "Bakker", bakker, Locale::En)
    } else {
        ("quote", "Acme", acme, Locale::Nl)
    };
    let names = (first.kind.as_str(), first.client_name.as_str());
    assert_eq!(names, (kind, name));
    assert_eq!((first.client_id, first.locale), (client, locale));
    let state = (first.status.as_str(), first.payable.as_str());
    assert_eq!(state, ("draft", "0.00"));
    let full = get_document(w.db(), w.org, first.id).await.unwrap();
    let stamps = (&first.created_at, &first.updated_at);
    assert_eq!(stamps, (&full.created_at, &full.updated_at));
    let mut listed = expected.clone();
    listed.retain(|id| invoices.contains(id));
    assert_eq!(listed.len(), 3);
    let by_kind = filter(Some("invoice"), None, None);
    let by_client = filter(None, Some(bakker), None);
    for query in [by_kind, by_client] {
        assert_eq!(w.list(w.org, query).await.unwrap(), listed);
    }
    let both = filter(Some("quote"), Some(bakker), None);
    assert!(w.list(w.org, both).await.unwrap().is_empty());
    let unknown = Some(documents::query::encode_cursor(Uuid::new_v4()));
    for (kind, cursor, code) in [
        (Some("credit"), None, "invalid_kind"),
        (None, Some("x".into()), "invalid_cursor"),
        (None, unknown, "invalid_cursor"),
    ] {
        let failed = w.list(w.org, filter(kind, None, cursor)).await;
        assert_eq!(failed.unwrap_err().code(), code);
    }
    w.drop().await;
    created.sort();
    (expected, created)
}

#[tokio::test]
async fn e8_list_pages_newest_first_and_filters() {
    list_in_order(None).await;
}

#[tokio::test]
async fn e8_list_breaks_created_at_ties_by_id_descending() {
    let (expected, by_id) = list_in_order(Some(TIE_SQL)).await;
    assert_eq!(expected, by_id.into_iter().rev().collect::<Vec<_>>());
}

#[tokio::test]
async fn e8_list_orders_by_created_at_before_id() {
    let (expected, by_id) = list_in_order(Some(REVERSE_SQL)).await;
    assert_eq!(expected, by_id);
}
