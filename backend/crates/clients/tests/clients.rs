#![cfg(test)]

use clients::{
    AddressInput, ArchiveClient, Client, ClientInput, CreateClient, ListQuery, RestoreClient,
    UpdateClient, get_client, list_clients,
};
use commands::{Command, execute};
use db::{Db, TestDb};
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

    async fn create(&self, name: &str) -> Client {
        let input = input(name);
        self.run(CreateClient { input }).await.unwrap()
    }

    async fn names(&self, q: &str, archived: bool) -> Vec<String> {
        let query = ListQuery {
            q: Some(q.into()),
            archived,
            ..ListQuery::default()
        };
        let page = list_clients(self.db(), self.org, query).await.unwrap();
        page.clients.into_iter().map(|c| c.name).collect()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn input(name: &str) -> ClientInput {
    ClientInput {
        kind: "company".into(),
        name: name.into(),
        email: None,
        phone: None,
        vat_number: None,
        coc_number: None,
        address: AddressInput::default(),
        payment_term_days: None,
        notes: None,
        document_locale: None,
    }
}

fn update(client: &Client, version: i32, name: &str) -> UpdateClient {
    UpdateClient {
        id: client.id,
        expected_version: version,
        input: input(name),
    }
}

fn code<T: std::fmt::Debug>(result: AppResult<T>) -> &'static str {
    result.unwrap_err().code().as_str()
}

#[tokio::test]
async fn e1_create_normalizes_and_audits_the_stored_values() {
    let w = World::new().await;
    let raw = ClientInput {
        vat_number: Some(" nl 1234.56.789.b01 ".into()),
        coc_number: Some("1234 5678".into()),
        email: Some(" Info@Example.NL ".into()),
        address: AddressInput {
            postal_code: Some("1234ab".into()),
            ..AddressInput::default()
        },
        ..input(" Acme BV ")
    };
    let client = w.run(CreateClient { input: raw }).await.unwrap();
    assert_eq!(client.version, 1);
    assert_eq!(client.name, "Acme BV");
    assert_eq!(client.vat_number.as_deref(), Some("NL123456789B01"));
    assert_eq!(client.coc_number.as_deref(), Some("12345678"));
    assert_eq!(client.address.postal_code.as_deref(), Some("1234 AB"));
    assert_eq!(client.address.country_code, "NL");
    assert_eq!(client.email.as_deref(), Some("info@example.nl"));
    assert_eq!(client.payment_term_days, 30);
    assert_eq!(client.archived_at, None);
    assert_eq!(client.created_at, client.updated_at);
    assert_eq!(get_client(w.db(), w.org, client.id).await.unwrap(), client);
    let sql = "SELECT input::text FROM audit_log WHERE command = 'clients.create' \
               AND outcome = 'ok'";
    let audit: String = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    let audit: Value = serde_json::from_str(&audit).unwrap();
    let stored = &audit["input"]["input"];
    assert_eq!(audit["output"], serde_json::to_value(&client).unwrap());
    assert_eq!(stored["vat_number"], "NL123456789B01");
    assert_eq!(stored["coc_number"], "12345678");
    assert_eq!(stored["address"]["postal_code"], "1234 AB");
    assert_eq!(stored["email"], "info@example.nl");
    assert_eq!(stored["name"], "Acme BV");
    w.drop().await;
}

#[tokio::test]
async fn e2_every_bad_field_is_reported_at_once() {
    let w = World::new().await;
    let raw = ClientInput {
        vat_number: Some("NL123".into()),
        coc_number: Some("123".into()),
        payment_term_days: Some(400),
        email: Some("x".into()),
        ..input("")
    };
    let error = w.run(CreateClient { input: raw }).await.unwrap_err();
    let AppError::Validation { fields } = &error else {
        panic!("expected AppError::Validation, got {error:?}")
    };
    let found: Vec<_> = fields
        .iter()
        .map(|f| (f.field.as_str(), f.code.as_str()))
        .collect();
    let expected = [
        ("name", "invalid_length"),
        ("email", "invalid_email"),
        ("vat_number", "invalid_vat_number"),
        ("coc_number", "invalid_coc_number"),
        ("payment_term_days", "invalid_range"),
    ];
    assert_eq!(found, expected);
    assert_eq!(error.status_code(), 422);
    let count = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM clients");
    assert_eq!(count.fetch_one(w.db().pool()).await.unwrap(), 0);
    w.drop().await;
}

#[tokio::test]
async fn e3_stale_updates_are_refused_and_missing_ids_are_not_found() {
    let w = World::new().await;
    let client = w.create("Acme").await;
    let first = w.run(update(&client, 1, "First")).await.unwrap();
    assert_eq!((first.version, first.name.as_str()), (2, "First"));
    assert_ne!(first.updated_at, client.updated_at);
    assert_eq!(first.created_at, client.created_at);
    let second = w.run(update(&client, 1, "Second")).await;
    assert_eq!(code(second), "stale_version");
    let stored = get_client(w.db(), w.org, client.id).await.unwrap();
    assert_eq!(stored, first);
    let third = w.run(update(&client, 2, "Third")).await.unwrap();
    assert_eq!((third.version, third.name.as_str()), (3, "Third"));
    let ghost = Client {
        id: Uuid::new_v4(),
        ..client
    };
    assert_eq!(w.run(update(&ghost, 1, "X")).await, Err(AppError::NotFound));
    let invalid = w.run(update(&ghost, 1, "")).await;
    assert_eq!(code(invalid), "validation_failed");
    w.drop().await;
}

#[tokio::test]
async fn e4_archive_and_restore_without_delete() {
    let w = World::new().await;
    let client = w.create("Acme").await;
    let archive = |version| ArchiveClient {
        id: client.id,
        expected_version: version,
    };
    let restore = |version| RestoreClient {
        id: client.id,
        expected_version: version,
    };
    assert_eq!(code(w.run(restore(1)).await), "not_archived");
    assert_eq!(code(w.run(archive(2)).await), "stale_version");
    let archived = w.run(archive(1)).await.unwrap();
    assert_eq!(archived.version, 2);
    assert!(archived.archived_at.is_some());
    assert!(w.names("", false).await.is_empty());
    assert_eq!(w.names("", true).await, ["Acme"]);
    assert_eq!(code(w.run(archive(2)).await), "already_archived");
    assert_eq!(code(w.run(restore(1)).await), "stale_version");
    let restored = w.run(restore(2)).await.unwrap();
    assert_eq!((restored.version, restored.archived_at), (3, None));
    assert_eq!(w.names("", false).await, ["Acme"]);
    assert!(w.names("", true).await.is_empty());
    assert_eq!(code(w.run(restore(3)).await), "not_archived");
    let missing = ArchiveClient {
        id: Uuid::new_v4(),
        expected_version: 1,
    };
    assert_eq!(w.run(missing).await, Err(AppError::NotFound));
    let mut tx = w.db().tenant_tx(w.org).await.unwrap();
    let error = sqlx::query("DELETE FROM clients")
        .execute(tx.conn())
        .await
        .unwrap_err();
    let state = error.as_database_error().and_then(|e| e.code());
    assert_eq!(state.as_deref(), Some("42501"), "{error}");
    tx.rollback().await.unwrap();
    assert_eq!(w.names("", false).await, ["Acme"]);
    w.drop().await;
}

#[tokio::test]
async fn e5_search_matches_literally_across_fields() {
    let w = World::new().await;
    for name in ["50% korting BV", "500 Euro BV", "snake_case BV", "Plain BV"] {
        w.create(name).await;
    }
    let tagged = ClientInput {
        vat_number: Some("DE123456789".into()),
        coc_number: Some("87654321".into()),
        email: Some("hello@tagged.example".into()),
        address: AddressInput {
            city: Some("Utrecht".into()),
            ..AddressInput::default()
        },
        ..input("Tagged")
    };
    w.run(CreateClient { input: tagged }).await.unwrap();
    assert_eq!(w.names("50%", false).await, ["50% korting BV"]);
    assert_eq!(w.names("_", false).await, ["snake_case BV"]);
    assert_eq!(w.names("\\", false).await, Vec::<String>::new());
    for q in ["de1234", "7654", "utrECHT", "TAGGED.example", " tagged "] {
        assert_eq!(w.names(q, false).await, ["Tagged"], "{q}");
    }
    assert_eq!(w.names("  ", false).await.len(), 5);
    assert_eq!(w.names("bv", false).await.len(), 4);
    w.drop().await;
}

#[tokio::test]
async fn e6_keyset_pages_cover_every_client_once_in_name_order() {
    let w = World::new().await;
    for name in [
        "delta", "Alpha", "echo", "Charlie", "bravo", "Golf", "foxtrot",
    ] {
        w.create(name).await;
    }
    let mut seen = Vec::new();
    let mut sizes = Vec::new();
    let mut cursor = None;
    loop {
        let query = ListQuery {
            limit: Some(3),
            cursor: cursor.clone(),
            ..ListQuery::default()
        };
        let page = list_clients(w.db(), w.org, query).await.unwrap();
        sizes.push(page.clients.len());
        seen.extend(page.clients.into_iter().map(|c| c.name));
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(sizes, [3, 3, 1]);
    let expected = [
        "Alpha", "bravo", "Charlie", "delta", "echo", "foxtrot", "Golf",
    ];
    assert_eq!(seen, expected);
    let all = list_clients(w.db(), w.org, ListQuery::default())
        .await
        .unwrap();
    assert_eq!((all.clients.len(), all.next_cursor), (7, None));
    let query = ListQuery {
        cursor: Some("not-a-cursor".into()),
        ..ListQuery::default()
    };
    let garbage = list_clients(w.db(), w.org, query).await;
    assert_eq!(code(garbage), "invalid_cursor");
    w.drop().await;
}

#[tokio::test]
async fn e7_tenants_never_see_or_change_each_others_clients() {
    let w = World::new().await;
    let mine = w.create("Mine").await;
    let create = CreateClient {
        input: input("Theirs"),
    };
    let theirs = w.run_in(w.other, R::Owner, create).await.unwrap();
    assert_eq!(w.names("", false).await, ["Mine"]);
    let page = list_clients(w.db(), w.other, ListQuery::default()).await;
    let listed = Client {
        contacts: None,
        ..theirs.clone()
    };
    assert_eq!(page.unwrap().clients, [listed]);
    assert_eq!(
        get_client(w.db(), w.org, theirs.id).await,
        Err(AppError::NotFound)
    );
    assert_eq!(
        w.run(update(&theirs, 1, "Taken")).await,
        Err(AppError::NotFound)
    );
    let archive = ArchiveClient {
        id: theirs.id,
        expected_version: 1,
    };
    assert_eq!(w.run(archive).await, Err(AppError::NotFound));
    let restore = RestoreClient {
        id: theirs.id,
        expected_version: 1,
    };
    assert_eq!(w.run(restore).await, Err(AppError::NotFound));
    let stored = get_client(w.db(), w.other, theirs.id).await.unwrap();
    assert_eq!(stored, theirs);
    assert_eq!(get_client(w.db(), w.org, mine.id).await.unwrap(), mine);
    w.drop().await;
}

#[tokio::test]
async fn e8_permissions_are_enforced_by_execute() {
    let w = World::new().await;
    let client = w.create("Acme").await;
    for role in [R::ReadOnly, R::Bookkeeper] {
        assert!(role_allows(role, Permission::ClientsRead), "{role:?}");
        let created = w.run_in(w.org, role, CreateClient { input: input("X") });
        assert_eq!(code(created.await), "permission_denied", "{role:?}");
        let updated = w.run_in(w.org, role, update(&client, 1, "X")).await;
        assert_eq!(code(updated), "permission_denied", "{role:?}");
    }
    assert_eq!(w.names("", false).await, ["Acme"]);
    assert!(get_client(w.db(), w.org, client.id).await.is_ok());
    let made = w.run_in(
        w.org,
        R::Member,
        CreateClient {
            input: input("Member Co"),
        },
    );
    let made = made.await.unwrap();
    let changed = w.run_in(w.org, R::Member, update(&made, 1, "Member BV"));
    assert_eq!(changed.await.unwrap().version, 2);
    let sql = "SELECT outcome, error_code, input::text FROM audit_log \
               WHERE command = 'clients.create' ORDER BY id";
    let rows: Vec<(String, Option<String>, String)> =
        sqlx::query_as(sql).fetch_all(w.db().pool()).await.unwrap();
    let outcomes: Vec<_> = rows
        .iter()
        .map(|r| (r.0.as_str(), r.1.as_deref()))
        .collect();
    let denied = ("denied", None);
    assert_eq!(outcomes, [("ok", None), denied, denied, ("ok", None)]);
    let input: Value = serde_json::from_str(&rows[1].2).unwrap();
    assert_eq!(input["input"]["name"], json!("X"));
    w.drop().await;
}

fn localized(name: &str, locale: &str) -> ClientInput {
    ClientInput {
        document_locale: Some(locale.into()),
        ..input(name)
    }
}

fn found_fields(error: &AppError) -> Vec<(&str, &str)> {
    let AppError::Validation { fields } = error else {
        panic!("expected AppError::Validation, got {error:?}")
    };
    fields
        .iter()
        .map(|f| (f.field.as_str(), f.code.as_str()))
        .collect()
}

#[tokio::test]
async fn document_locale_follows_the_organization_default() {
    let w = World::new().await;
    let acme = w.create("Acme").await;
    assert_eq!(acme.document_locale, Locale::Nl);
    let sql = "UPDATE organizations SET default_locale = 'en' WHERE id = $1";
    let query = sqlx::query(sql).bind(w.org.as_uuid());
    query.execute(w.db().pool()).await.unwrap();
    let stored = get_client(w.db(), w.org, acme.id).await.unwrap();
    assert_eq!(stored.document_locale, Locale::Nl);
    let later = w.create("Later").await;
    assert_eq!(later.document_locale, Locale::En);
    let theirs = w.run_in(w.other, R::Owner, CreateClient { input: input("T") });
    assert_eq!(theirs.await.unwrap().document_locale, Locale::Nl);
    let reset = w.run(update(&acme, 1, "Acme")).await.unwrap();
    assert_eq!(reset.document_locale, Locale::En);
    let pinned = UpdateClient {
        input: localized("Acme", "nl"),
        ..update(&acme, 2, "Acme")
    };
    assert_eq!(w.run(pinned).await.unwrap().document_locale, Locale::Nl);
    let archive = ArchiveClient {
        id: acme.id,
        expected_version: 3,
    };
    assert_eq!(w.run(archive).await.unwrap().document_locale, Locale::Nl);
    let restore = RestoreClient {
        id: acme.id,
        expected_version: 4,
    };
    assert_eq!(w.run(restore).await.unwrap().document_locale, Locale::Nl);
    let page = list_clients(w.db(), w.org, ListQuery::default()).await;
    let locales: Vec<_> = page
        .unwrap()
        .clients
        .iter()
        .map(|c| c.document_locale)
        .collect();
    assert_eq!(locales, [Locale::Nl, Locale::En]);
    w.drop().await;
}

#[tokio::test]
async fn document_locale_is_validated_with_the_other_fields() {
    let w = World::new().await;
    let english = w
        .run(CreateClient {
            input: localized("Acme", "en"),
        })
        .await;
    let english = english.unwrap();
    assert_eq!(english.document_locale, Locale::En);
    let stored = get_client(w.db(), w.org, english.id).await.unwrap();
    assert_eq!(stored.document_locale, Locale::En);
    let error = w
        .run(CreateClient {
            input: localized("", "fr"),
        })
        .await
        .unwrap_err();
    let expected = [
        ("name", "invalid_length"),
        ("document_locale", "invalid_locale"),
    ];
    assert_eq!(found_fields(&error), expected);
    assert_eq!(error.status_code(), 422);
    for bad in ["NL", "en-GB", ""] {
        let changed = UpdateClient {
            input: localized("Acme", bad),
            ..update(&english, 1, "Acme")
        };
        let error = w.run(changed).await.unwrap_err();
        assert_eq!(
            found_fields(&error),
            [("document_locale", "invalid_locale")]
        );
    }
    let sql = "SELECT input::text FROM audit_log WHERE command = 'clients.create'                AND outcome = 'ok'";
    let audit: String = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    let audit: Value = serde_json::from_str(&audit).unwrap();
    assert_eq!(audit["input"]["input"]["document_locale"], "en");
    w.drop().await;
}
