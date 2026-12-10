#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{
    AddLine, CreateDocument, Document, DocumentQuery, HeaderInput, LineInput, LineVat,
    UpdateHeader, get_document, list_documents,
};
use kernel::{
    Actor, ActorKind, AppError, AppResult, Locale, MembershipRole as R, Permission, TenantId,
    UserId, role_allows,
};
use serde_json::{Value, json};
use sqlx::types::Uuid;

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    user: UserId,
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
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            org: orgs[0],
            other: orgs[1],
            user: UserId::from_uuid(user),
            test_db,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn client_in(&self, org: TenantId, name: &str, locale: &str, archived: bool) -> Uuid {
        let sql = "INSERT INTO clients (organization_id, kind, name, document_locale, archived_at) \
                   VALUES ($1, 'company', $2, $3, CASE WHEN $4 THEN now() END) RETURNING id";
        let query = sqlx::query_scalar(sql).bind(org.as_uuid()).bind(name);
        let query = query.bind(locale).bind(archived);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn client(&self, name: &str, locale: &str) -> Uuid {
        self.client_in(self.org, name, locale, false).await
    }

    async fn run_in<C: Command>(&self, org: TenantId, role: R, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, org, role, cmd).await
    }

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        self.run_in(self.org, R::Owner, cmd).await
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
    }
}

fn line(description: &str, quantity: &str, price: &str, vat: (&str, u32)) -> LineInput {
    LineInput {
        description: description.into(),
        quantity: quantity.into(),
        unit: "piece".into(),
        unit_price: price.into(),
        vat: LineVat {
            category: vat.0.into(),
            basis_points: vat.1,
        },
        kind: None,
        optional: None,
        tiers: None,
    }
}

fn add(document: &Document, line: LineInput) -> AddLine {
    AddLine {
        id: document.id,
        expected_version: document.version,
        line,
        position: None,
    }
}

fn fields<T: std::fmt::Debug>(result: AppResult<T>) -> Vec<(String, &'static str)> {
    let Err(AppError::Validation { fields }) = result else {
        unreachable!("{result:?}")
    };
    fields.into_iter().map(|f| (f.field, f.code)).collect()
}

fn pairs(expected: &[(&str, &'static str)]) -> Vec<(String, &'static str)> {
    expected.iter().map(|(f, c)| (f.to_string(), *c)).collect()
}

fn totals(document: &Document) -> Value {
    serde_json::to_value(&document.totals).unwrap()
}

#[tokio::test]
async fn e1_create_takes_the_client_language_and_starts_empty() {
    let w = World::new().await;
    let client = w.client("Acme", "en").await;
    let document = w.create("quote", header(client)).await;
    assert_eq!(document.kind, "quote");
    assert_eq!(document.status, "draft");
    assert_eq!(document.client_id, client);
    assert_eq!(document.locale, Locale::En);
    assert_eq!(document.currency, "EUR");
    assert_eq!(document.discount_basis_points, None);
    assert_eq!(document.notes, None);
    assert_eq!(document.version, 1);
    assert!(document.lines.is_empty());
    let zero = json!({
        "lines_net": "0.00", "allowance_total": "0.00", "tax_exclusive": "0.00",
        "vat_total": "0.00", "payable": "0.00", "breakdown": [],
    });
    assert_eq!(totals(&document), zero);
    assert_eq!(document.created_at, document.updated_at);
    assert_eq!(get_document(w.db(), w.org, document.id).await, Ok(document));
    let chosen = HeaderInput {
        locale: Some("nl".into()),
        discount_basis_points: Some(250),
        notes: Some("  Thanks  ".into()),
        ..header(client)
    };
    let invoice = w.create("invoice", chosen).await;
    assert_eq!(invoice.locale, Locale::Nl);
    assert_eq!(invoice.discount_basis_points, Some(250));
    assert_eq!(invoice.notes.as_deref(), Some("Thanks"));
    let sql = "SELECT input::text FROM audit_log WHERE command = 'documents.create' \
               AND outcome = 'ok' ORDER BY id DESC LIMIT 1";
    let audit: String = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    let audit: Value = serde_json::from_str(&audit).unwrap();
    let expected = json!({ "kind": "invoice", "header": {
        "client_id": client.to_string(), "locale": "nl",
        "discount_basis_points": 250, "notes": "Thanks",
    }});
    assert_eq!(audit, expected);
    let archived = w.client_in(w.org, "Old", "nl", true).await;
    let foreign = w.client_in(w.other, "Theirs", "nl", false).await;
    for (client, code) in [
        (archived, "client_archived"),
        (foreign, "unknown_client"),
        (Uuid::new_v4(), "unknown_client"),
    ] {
        let kind = "quote".into();
        let result = w
            .run(CreateDocument {
                kind,
                header: header(client),
            })
            .await;
        assert_eq!(fields(result), pairs(&[("client_id", code)]));
    }
    let kind = "credit".into();
    let result = w
        .run(CreateDocument {
            kind,
            header: header(client),
        })
        .await;
    assert_eq!(fields(result), pairs(&[("kind", "invalid_kind")]));
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM documents")
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(count, 2);
    w.drop().await;
}

#[tokio::test]
async fn e1_update_header_replaces_every_field() {
    let w = World::new().await;
    let english = w.client("Acme", "en").await;
    let dutch = w.client("Bakker", "nl").await;
    let first = HeaderInput {
        discount_basis_points: Some(500),
        notes: Some("old".into()),
        ..header(english)
    };
    let document = w.create("quote", first).await;
    let update = |version, header| UpdateHeader {
        id: document.id,
        expected_version: version,
        header,
    };
    let updated = w.run(update(1, header(dutch))).await.unwrap();
    assert_eq!(updated.client_id, dutch);
    assert_eq!(updated.locale, Locale::Nl);
    assert_eq!(updated.discount_basis_points, None);
    assert_eq!(updated.notes, None);
    assert_eq!(updated.version, 2);
    assert_eq!(updated.created_at, document.created_at);
    assert_ne!(updated.updated_at, document.updated_at);
    let stale = w.run(update(1, header(english))).await.unwrap_err();
    assert_eq!(stale.code(), "stale_version");
    let archived = w.client_in(w.org, "Old", "nl", true).await;
    let refused = w.run(update(2, header(archived))).await;
    assert_eq!(fields(refused), pairs(&[("client_id", "client_archived")]));
    let missing = UpdateHeader {
        id: Uuid::new_v4(),
        expected_version: 1,
        header: header(dutch),
    };
    assert_eq!(w.run(missing).await, Err(AppError::NotFound));
    let stored = get_document(w.db(), w.org, document.id).await.unwrap();
    assert_eq!(stored, updated);
    w.drop().await;
}

#[tokio::test]
async fn e2_worked_example_gives_the_009_totals() {
    let w = World::new().await;
    let client = w.client("Acme", "nl").await;
    let discounted = HeaderInput {
        discount_basis_points: Some(500),
        ..header(client)
    };
    let mut document = w.create("invoice", discounted).await;
    for (text, price, vat) in [
        ("Design", "100.00", ("S", 2100)),
        ("Print", "50.00", ("S", 900)),
        ("Export", "10.00", ("Z", 0)),
    ] {
        let line = line(text, "1", price, vat);
        document = w.run(add(&document, line)).await.unwrap();
    }
    let group = |c: &str, p: u32, n: &str, a: &str, t: &str, x: &str| {
        json!({ "category": c, "basis_points": p, "lines_net": n,
                "allowance": a, "taxable": t, "tax": x })
    };
    let expected = json!({
        "lines_net": "160.00", "allowance_total": "8.00", "tax_exclusive": "152.00",
        "vat_total": "24.23", "payable": "176.23",
        "breakdown": [
            group("S", 2100, "100.00", "5.00", "95.00", "19.95"),
            group("S", 900, "50.00", "2.50", "47.50", "4.28"),
            group("Z", 0, "10.00", "0.50", "9.50", "0.00"),
        ],
    });
    assert_eq!(totals(&document), expected);
    assert_eq!(document.version, 4);
    let page = list_documents(w.db(), w.org, DocumentQuery::default()).await;
    assert_eq!(page.unwrap().documents[0].payable, "176.23");
    w.drop().await;
}

#[tokio::test]
async fn e3_precision_survives_storage() {
    let w = World::new().await;
    let client = w.client("Acme", "nl").await;
    let document = w.create("quote", header(client)).await;
    let line = line("Bolts", "2500000", "0.0125", ("S", 2100));
    let document = w.run(add(&document, line)).await.unwrap();
    let stored = &document.lines[0];
    assert_eq!(stored.net, "31250.00");
    assert_eq!(stored.quantity, "2500000");
    assert_eq!(stored.unit_price, "0.0125");
    let read = get_document(w.db(), w.org, document.id).await.unwrap();
    assert_eq!(read.lines[0].quantity, "2500000");
    assert_eq!(read.lines[0].unit_price, "0.0125");
    assert_eq!(read.totals.payable, "37812.50");
    w.drop().await;
}

#[tokio::test]
async fn e4_one_add_line_reports_all_five_field_errors() {
    let w = World::new().await;
    let client = w.client("Acme", "nl").await;
    let document = w.create("quote", header(client)).await;
    let mut bad = line("", "1,5", "abc", ("S", 0));
    bad.unit = "bucket".into();
    let error = w.run(add(&document, bad)).await.unwrap_err();
    assert_eq!(error.status_code(), 422);
    let expected = pairs(&[
        ("line.description", "invalid_length"),
        ("line.quantity", "invalid_quantity"),
        ("line.unit", "invalid_unit"),
        ("line.unit_price", "invalid_price"),
        ("line.vat", "invalid_rate"),
    ]);
    assert_eq!(fields::<()>(Err(error)), expected);
    let read = get_document(w.db(), w.org, document.id).await.unwrap();
    assert_eq!(read, document);
    w.drop().await;
}

#[tokio::test]
async fn e8_tenants_are_isolated_and_roles_are_enforced() {
    let w = World::new().await;
    let client = w.client("Acme", "nl").await;
    let document = w.create("quote", header(client)).await;
    assert_eq!(
        get_document(w.db(), w.other, document.id).await,
        Err(AppError::NotFound)
    );
    let theirs = w.list(w.other, DocumentQuery::default()).await.unwrap();
    assert!(theirs.is_empty());
    let added = w.run_in(
        w.other,
        R::Owner,
        add(&document, line("x", "1", "1", ("Z", 0))),
    );
    assert_eq!(added.await, Err(AppError::NotFound));
    let update = UpdateHeader {
        id: document.id,
        expected_version: 1,
        header: header(client),
    };
    let updated = w.run_in(w.other, R::Owner, update).await;
    assert_eq!(fields(updated), pairs(&[("client_id", "unknown_client")]));
    for role in [R::ReadOnly, R::Bookkeeper] {
        assert!(role_allows(role, Permission::DocumentsRead), "{role:?}");
        let read = get_document(w.db(), w.org, document.id).await;
        assert_eq!(read.unwrap().id, document.id);
        let kind = "quote".into();
        let created = w.run_in(
            w.org,
            role,
            CreateDocument {
                kind,
                header: header(client),
            },
        );
        assert_eq!(created.await.unwrap_err().code(), "permission_denied");
        let added = w.run_in(w.org, role, add(&document, line("x", "1", "1", ("Z", 0))));
        assert_eq!(added.await.unwrap_err().code(), "permission_denied");
    }
    let kind = "invoice".into();
    let created = w.run_in(
        w.org,
        R::Member,
        CreateDocument {
            kind,
            header: header(client),
        },
    );
    let created = created.await.unwrap();
    let edited = w.run_in(
        w.org,
        R::Member,
        add(&created, line("x", "1", "1", ("Z", 0))),
    );
    assert_eq!(edited.await.unwrap().version, 2);
    let unchanged = get_document(w.db(), w.org, document.id).await.unwrap();
    assert_eq!(unchanged, document);
    w.drop().await;
}

#[tokio::test]
async fn e8_list_pages_newest_first_and_filters() {
    let w = World::new().await;
    let acme = w.client("Acme", "nl").await;
    let bakker = w.client("Bakker", "en").await;
    let mut created = Vec::new();
    for index in 0..7 {
        let (kind, client) = if index % 3 == 0 {
            ("invoice", bakker)
        } else {
            ("quote", acme)
        };
        created.push(w.create(kind, header(client)).await.id);
    }
    created.reverse();
    let mut seen = Vec::new();
    let mut cursor = None;
    let mut sizes = Vec::new();
    loop {
        let query = DocumentQuery {
            limit: Some(3),
            cursor: cursor.clone(),
            ..DocumentQuery::default()
        };
        let page = list_documents(w.db(), w.org, query).await.unwrap();
        sizes.push(page.documents.len());
        seen.extend(page.documents.iter().map(|d| d.id));
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(sizes, [3, 3, 1]);
    assert_eq!(seen, created);
    let page = list_documents(w.db(), w.org, DocumentQuery::default())
        .await
        .unwrap();
    let first = &page.documents[0];
    assert_eq!(first.id, created[0]);
    assert_eq!(
        (first.kind.as_str(), first.client_name.as_str()),
        ("invoice", "Bakker")
    );
    assert_eq!((first.client_id, first.locale), (bakker, Locale::En));
    assert_eq!(
        (first.status.as_str(), first.payable.as_str()),
        ("draft", "0.00")
    );
    let full = get_document(w.db(), w.org, first.id).await.unwrap();
    assert_eq!(
        (&first.created_at, &first.updated_at),
        (&full.created_at, &full.updated_at)
    );
    let invoices: Vec<_> = [0, 3, 6].map(|i| created[i]).to_vec();
    let kind = Some("invoice".to_string());
    let by_kind = DocumentQuery {
        kind,
        ..DocumentQuery::default()
    };
    assert_eq!(w.list(w.org, by_kind).await.unwrap(), invoices);
    let client_id = Some(bakker);
    let by_client = DocumentQuery {
        client_id,
        ..DocumentQuery::default()
    };
    assert_eq!(w.list(w.org, by_client).await.unwrap(), invoices);
    let both = DocumentQuery {
        kind: Some("quote".into()),
        client_id: Some(bakker),
        ..DocumentQuery::default()
    };
    assert!(w.list(w.org, both).await.unwrap().is_empty());
    for (query, code) in [
        (
            DocumentQuery {
                kind: Some("credit".into()),
                ..DocumentQuery::default()
            },
            "invalid_kind",
        ),
        (
            DocumentQuery {
                cursor: Some("x".into()),
                ..DocumentQuery::default()
            },
            "invalid_cursor",
        ),
    ] {
        assert_eq!(w.list(w.org, query).await.unwrap_err().code(), code);
    }
    let cursor = documents::query::encode_cursor(Uuid::new_v4());
    let unknown = DocumentQuery {
        cursor: Some(cursor),
        ..DocumentQuery::default()
    };
    assert_eq!(
        w.list(w.org, unknown).await.unwrap_err().code(),
        "invalid_cursor"
    );
    w.drop().await;
}
