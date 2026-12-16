#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{
    CreateDocument, Document, DocumentQuery, HeaderInput, UpdateHeader, get_document,
    list_documents,
};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use serde_json::{Value, json};
use sqlx::types::Uuid;

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    user: UserId,
    client: Uuid,
}

type Stored = (Option<String>, Option<String>);

fn s(value: &str) -> Option<String> {
    Some(value.to_string())
}

fn texts(document: &Document) -> (Option<&str>, Option<&str>) {
    (document.subject.as_deref(), document.intro.as_deref())
}

fn fields<T: std::fmt::Debug>(result: AppResult<T>) -> Vec<(String, &'static str)> {
    let Err(AppError::Validation { fields }) = result else {
        panic!("expected a validation error, got {result:?}")
    };
    fields
        .into_iter()
        .map(|field| (field.field, field.code.as_str()))
        .collect()
}

fn one(field: &str, code: &'static str) -> Vec<(String, &'static str)> {
    vec![(field.to_string(), code)]
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let mut orgs = Vec::new();
        for slug in ["alpha", "beta"] {
            let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
            let id = sqlx::query_scalar(sql).bind(slug).fetch_one(pool).await;
            orgs.push(TenantId::from_uuid(id.unwrap()));
        }
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@example.com', 'U') \
                   RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name) \
                   VALUES ($1, 'company', 'Fictional Buyer BV') RETURNING id";
        let client = sqlx::query_scalar(sql).bind(orgs[0].as_uuid());
        World {
            org: orgs[0],
            other: orgs[1],
            user: UserId::from_uuid(user),
            client: client.fetch_one(pool).await.unwrap(),
            test_db,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, self.org, R::Owner, cmd).await
    }

    fn header(&self, subject: Option<String>, intro: Option<String>) -> HeaderInput {
        HeaderInput {
            client_id: self.client,
            locale: None,
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
            subject,
            intro,
        }
    }

    async fn create(&self, header: HeaderInput) -> AppResult<Document> {
        let kind = "quote".into();
        self.run(CreateDocument { kind, header }).await
    }

    async fn update(&self, document: &Document, header: HeaderInput) -> AppResult<Document> {
        let update = UpdateHeader {
            id: document.id,
            expected_version: document.version,
            header,
        };
        self.run(update).await
    }

    async fn stored(&self, id: Uuid) -> Stored {
        let sql = "SELECT subject, intro FROM documents WHERE id = $1";
        let query = sqlx::query_as(sql).bind(id);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn audit(&self, command: &str) -> Value {
        let sql = "SELECT input::text FROM audit_log WHERE command = $1 AND outcome = 'ok' \
                   ORDER BY id DESC LIMIT 1";
        let query = sqlx::query_scalar(sql).bind(command);
        let input: String = query.fetch_one(self.db().pool()).await.unwrap();
        let input: Value = serde_json::from_str(&input).unwrap();
        input["input"]["header"].clone()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

#[tokio::test]
async fn e2_create_stores_both_texts_trimmed_and_get_returns_them() {
    let w = World::new().await;
    let header = w.header(s("  Huisstijl najaar "), s("  Regel één\nRegel twee  "));
    let created = w.create(header).await.unwrap();
    let expected = (Some("Huisstijl najaar"), Some("Regel één\nRegel twee"));
    assert_eq!(texts(&created), expected);
    assert_eq!(
        w.stored(created.id).await,
        (s("Huisstijl najaar"), s("Regel één\nRegel twee"))
    );
    let loaded = get_document(w.db(), w.org, created.id).await.unwrap();
    assert_eq!(texts(&loaded), expected);
    let audit = w.audit("documents.create").await;
    assert_eq!(audit["subject"], json!("Huisstijl najaar"));
    assert_eq!(audit["intro"], json!("Regel één\nRegel twee"));
    let hidden = get_document(w.db(), w.other, created.id).await;
    assert_eq!(hidden, Err(AppError::NotFound));
    w.drop().await;
}

#[tokio::test]
async fn e1_a_subject_of_two_hundred_is_stored_and_one_more_is_refused() {
    let w = World::new().await;
    let longest = "é".repeat(200);
    let created = w
        .create(w.header(Some(longest.clone()), None))
        .await
        .unwrap();
    assert_eq!(w.stored(created.id).await, (Some(longest), None));
    let refused = w.create(w.header(Some("s".repeat(201)), None)).await;
    assert_eq!(fields(refused), one("subject", "invalid_length"));
    let refused = w.create(w.header(None, Some("i".repeat(4001)))).await;
    assert_eq!(fields(refused), one("intro", "invalid_length"));
    let longest = "i".repeat(4000);
    let created = w
        .create(w.header(None, Some(longest.clone())))
        .await
        .unwrap();
    assert_eq!(w.stored(created.id).await, (None, Some(longest)));
    w.drop().await;
}

#[tokio::test]
async fn a_subject_with_a_line_break_is_refused() {
    let w = World::new().await;
    let refused = w.create(w.header(s("Huisstijl\nnajaar"), None)).await;
    assert_eq!(fields(refused), one("subject", "subject_single_line"));
    let draft = w.create(w.header(None, None)).await.unwrap();
    let refused = w
        .update(&draft, w.header(s("Huisstijl\r\nnajaar"), None))
        .await;
    assert_eq!(fields(refused), one("subject", "subject_single_line"));
    assert_eq!(w.stored(draft.id).await, (None, None));
    w.drop().await;
}

#[tokio::test]
async fn e3_update_header_sets_and_clears_both_texts() {
    let w = World::new().await;
    let draft = w.create(w.header(None, None)).await.unwrap();
    assert_eq!(texts(&draft), (None, None));
    let header = w.header(s(" Jubileumboek "), s("Hierbij onze offerte.\nTot ziens."));
    let set = w.update(&draft, header).await.unwrap();
    let expected = (
        Some("Jubileumboek"),
        Some("Hierbij onze offerte.\nTot ziens."),
    );
    assert_eq!(texts(&set), expected);
    let audit = w.audit("documents.update_header").await;
    assert_eq!(audit["subject"], json!("Jubileumboek"));
    assert_eq!(audit["intro"], json!("Hierbij onze offerte.\nTot ziens."));
    let cleared = w.update(&set, w.header(s(""), s("   "))).await.unwrap();
    assert_eq!(texts(&cleared), (None, None));
    assert_eq!(w.stored(draft.id).await, (None, None));
    let audit = w.audit("documents.update_header").await;
    assert_eq!(
        (&audit["subject"], &audit["intro"]),
        (&Value::Null, &Value::Null)
    );
    w.drop().await;
}

#[tokio::test]
async fn the_document_list_does_not_carry_the_texts() {
    let w = World::new().await;
    let header = w.header(s("Huisstijl najaar"), s("Regel één"));
    let created = w.create(header).await.unwrap();
    let query = DocumentQuery {
        kind: None,
        client_id: None,
        limit: None,
        cursor: None,
    };
    let page = list_documents(w.db(), w.org, query).await.unwrap();
    assert_eq!(page.documents[0].id, created.id);
    let summary = serde_json::to_value(&page.documents[0]).unwrap();
    assert_eq!(summary.get("subject"), None);
    assert_eq!(summary.get("intro"), None);
    w.drop().await;
}
