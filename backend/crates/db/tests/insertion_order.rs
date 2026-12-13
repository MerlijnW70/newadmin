#![cfg(test)]

use std::borrow::Cow;
use std::path::PathBuf;

use db::Db;
use db::testing::{admin_url, with_database};
use sqlx::migrate::Migrator;
use sqlx::{Connection, PgConnection};

const SEQUENCE_VERSION: i64 = 50;
const LATER: &str = "2026-01-01 02:00:00+00";
const EARLIER: &str = "2026-01-01 00:00:00+00";
const ORG: &str = "00000000-0000-0000-0000-000000000001";
const USER: &str = "00000000-0000-0000-0000-000000000001";

struct Table {
    name: &'static str,
    insert: &'static str,
    label: &'static str,
}

const fn table(name: &'static str, insert: &'static str, label: &'static str) -> Table {
    Table {
        name,
        insert,
        label,
    }
}

const BY_ID: &str = "right(id::text, 1)";

const TABLES: [Table; 15] = [
    table(
        "organizations",
        "(id, name, slug, created_at) VALUES ({id}, 'Fictional {n}', 'fictional-{n}', {at})",
        BY_ID,
    ),
    table(
        "memberships",
        "(organization_id, user_id, role, created_at) VALUES ({id}, {user}, 'member', {at})",
        "right(organization_id::text, 1)",
    ),
    table(
        "sessions",
        "(token_hash, user_id, csrf_hash, expires_at, created_at) \
         VALUES (decode('0{n}', 'hex'), {user}, decode('0{n}', 'hex'), '2027-01-01', {at})",
        "ltrim(encode(token_hash, 'hex'), '0')",
    ),
    table(
        "invitations",
        "(id, organization_id, email, role, token_hash, expires_at, created_at) \
         VALUES ({id}, {org}, 'invite{n}@example.com', 'member', decode('0{n}', 'hex'), \
         '2027-01-01', {at})",
        BY_ID,
    ),
    table(
        "passkeys",
        "(id, user_id, name, credential_id, passkey, created_at) \
         VALUES ({id}, {user}, 'Key {n}', decode('0{n}', 'hex'), '{}', {at})",
        BY_ID,
    ),
    table(
        "account_mails",
        "(id, user_id, to_address, subject, kind, created_at) \
         VALUES ({id}, {user}, 'user@example.com', 'Fictional {n}', 'verify_email', {at})",
        BY_ID,
    ),
    table(
        "ai_usage",
        "(id, organization_id, user_id, mode, model, rounds, created_at) \
         VALUES ({id}, {org}, {user}, 'demo', 'fictional-model', {n}, {at})",
        BY_ID,
    ),
    table(
        "clients",
        "(id, organization_id, kind, name, created_at) \
         VALUES ({id}, {org}, 'company', 'Client {n}', {at})",
        BY_ID,
    ),
    table(
        "documents",
        "(id, organization_id, client_id, kind, status, locale, number, issue_date, \
         seller, buyer, created_at) VALUES ({id}, {org}, {org}, 'invoice', 'imported', 'en', \
         'F-2026-000{n}', '2026-01-0{n}', '{}', '{}', {at})",
        BY_ID,
    ),
    table(
        "payments",
        "(id, organization_id, document_id, created_by, paid_on, amount, method, created_at) \
         VALUES ({id}, {org}, {org}, {user}, '2026-01-10', {n}, 'cash', {at})",
        BY_ID,
    ),
    table(
        "bank_statements",
        "(id, organization_id, imported_by, file_sha256, statement_ref, account_iban, \
         created_at) VALUES ({id}, {org}, {user}, repeat('{n}', 64), 'S-{n}', \
         'DE89370400440532013000', {at})",
        BY_ID,
    ),
    table(
        "import_runs",
        "(id, organization_id, source, report, created_at) \
         VALUES ({id}, {org}, 'csv', '{}', {at})",
        BY_ID,
    ),
    table(
        "ai_proposals",
        "(id, organization_id, created_by, due_at, status, summary, created_at) \
         VALUES ({id}, {org}, {user}, '2027-01-01', 'pending', 'Fictional {n}', {at})",
        BY_ID,
    ),
    table(
        "agent_grants",
        "(id, tenant_id, user_id, kind, name, scopes, expires_at, created_at) \
         VALUES ({id}, {org}, {user}, 'personal', 'Grant {n}', ARRAY['tools:read'], \
         '2027-01-01', {at})",
        BY_ID,
    ),
    table(
        "outbox_events",
        "(id, tenant_id, topic, payload, created_at) \
         VALUES ({id}, {org}, 'fictional.event', '{}', {at})",
        BY_ID,
    ),
];

fn manifest_dir() -> PathBuf {
    let dir = std::env::var("CARGO_MANIFEST_DIR")
        .expect("CARGO_MANIFEST_DIR is not set; run this test with cargo test");
    PathBuf::from(dir)
}

async fn migrator(before: Option<i64>) -> Migrator {
    let dir = manifest_dir().join("../../migrations");
    let mut migrator = Migrator::new(dir).await.unwrap();
    if let Some(version) = before {
        let kept = migrator.migrations.iter().filter(|m| m.version < version);
        migrator.migrations = Cow::Owned(kept.cloned().collect());
    }
    migrator
}

async fn admin(statement: &str) {
    let mut admin = PgConnection::connect(&admin_url()).await.unwrap();
    sqlx::query(statement).execute(&mut admin).await.unwrap();
    admin.close().await.unwrap();
}

fn insert(table: &Table, n: u32, at: &str) -> String {
    let values = table
        .insert
        .replace("{id}", &format!("'00000000-0000-0000-0000-00000000000{n}'"))
        .replace("{org}", &format!("'{ORG}'"))
        .replace("{user}", &format!("'{USER}'"))
        .replace("{at}", &format!("'{at}'"))
        .replace("{n}", &n.to_string());
    format!("INSERT INTO {} {values}", table.name)
}

async fn execute(db: &Db, sql: &str) {
    sqlx::query(sql).execute(db.pool()).await.unwrap();
}

async fn text(db: &Db, sql: &str) -> String {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn seed(db: &Db) {
    let user = format!(
        "INSERT INTO users (id, email, display_name) VALUES ('{USER}', 'user@example.com', 'U')"
    );
    execute(db, &user).await;
    for table in &TABLES {
        for (n, at) in [(1, LATER), (2, EARLIER), (3, EARLIER)] {
            execute(db, &insert(table, n, at)).await;
        }
    }
}

async fn column(db: &Db, table: &str) -> String {
    let sql = format!(
        "SELECT coalesce(max(is_nullable || ' ' || is_identity || ' ' || identity_generation), '') \
         FROM information_schema.columns \
         WHERE table_schema = 'public' AND table_name = '{table}' AND column_name = 'seq'"
    );
    text(db, &sql).await
}

async fn unique_seq_indexes(db: &Db, table: &str) -> i64 {
    let sql = "SELECT count(*) FROM pg_index i JOIN pg_attribute a \
               ON a.attrelid = i.indrelid AND a.attnum = ANY(i.indkey) \
               WHERE i.indrelid = $1::regclass AND i.indisunique AND a.attname = 'seq'";
    let query = sqlx::query_scalar(sql).bind(table);
    query.fetch_one(db.pool()).await.unwrap()
}

async fn check(db: &Db, table: &Table) {
    let name = table.name;
    let label = table.label;
    let order = format!("SELECT string_agg({label}, ',' ORDER BY seq) FROM {name}");
    assert_eq!(text(db, &order).await, "2,3,1", "{name}");
    let numbers = format!("SELECT string_agg(seq::text, ',' ORDER BY seq) FROM {name}");
    assert_eq!(text(db, &numbers).await, "1,2,3", "{name}");
    assert_eq!(column(db, name).await, "NO YES ALWAYS", "{name}");
    assert!(unique_seq_indexes(db, name).await >= 1, "{name}");
    execute(db, &insert(table, 4, EARLIER)).await;
    let newest =
        format!("SELECT {label} || ':' || seq::text FROM {name} ORDER BY seq DESC LIMIT 1");
    assert_eq!(text(db, &newest).await, "4:4", "{name}");
}

async fn index(db: &Db, name: &str) -> Option<String> {
    let sql = "SELECT indexdef FROM pg_indexes WHERE indexname = $1";
    let query = sqlx::query_scalar(sql).bind(name);
    query.fetch_optional(db.pool()).await.unwrap()
}

async fn check_list_indexes(db: &Db) {
    for gone in [
        "audit_log_organization_created_idx",
        "documents_created_idx",
        "bank_statements_created_idx",
        "ai_proposals_organization_created_idx",
        "agent_grants_tenant_user_idx",
        "outbox_events_unrouted_idx",
        "outbox_events_tenant_created_idx",
    ] {
        assert_eq!(index(db, gone).await, None, "{gone}");
    }
    for (name, columns) in [
        ("ai_usage_organization_seq_idx", "(organization_id, seq)"),
        (
            "documents_organization_seq_idx",
            "(organization_id, seq DESC)",
        ),
        (
            "bank_statements_organization_seq_idx",
            "(organization_id, seq DESC)",
        ),
        (
            "ai_proposals_organization_seq_idx",
            "(organization_id, seq DESC)",
        ),
        (
            "agent_grants_tenant_user_seq_idx",
            "(tenant_id, user_id, seq DESC)",
        ),
        ("outbox_events_tenant_seq_idx", "(tenant_id, seq DESC)"),
        (
            "outbox_events_unrouted_seq_idx",
            "(seq) WHERE (routed_at IS NULL)",
        ),
    ] {
        let found = index(db, name).await.unwrap_or_default();
        assert!(found.starts_with("CREATE UNIQUE INDEX"), "{name}: {found}");
        assert!(found.ends_with(columns), "{name}: {found}");
    }
    let audit = index(db, "audit_log_organization_id_idx").await;
    let audit = audit.unwrap_or_default();
    assert!(audit.starts_with("CREATE INDEX"), "{audit}");
    assert!(audit.ends_with("(organization_id, id DESC)"), "{audit}");
    assert_eq!(column(db, "audit_log").await, "");
    assert_eq!(column(db, "auth_events").await, "");
}

async fn enabled_guards(db: &Db) -> String {
    let sql = "SELECT string_agg(tgrelid::regclass::text || ':' || tgenabled::text, ',' \
               ORDER BY tgrelid::regclass::text, tgname) FROM pg_trigger \
               WHERE NOT tgisinternal AND tgrelid IN ('documents'::regclass, 'payments'::regclass)";
    text(db, sql).await
}

#[tokio::test]
async fn e1_existing_rows_are_numbered_in_created_at_then_key_order() {
    let name = format!("test_scratch_seq_{}", uuid::Uuid::new_v4().simple());
    admin(&format!("CREATE DATABASE \"{name}\"")).await;
    let db = Db::connect(&with_database(&admin_url(), &name), 2)
        .await
        .unwrap();
    migrator(Some(SEQUENCE_VERSION))
        .await
        .run(db.pool())
        .await
        .unwrap();
    let guards = enabled_guards(&db).await;
    assert!(!guards.is_empty());
    seed(&db).await;
    migrator(None).await.run(db.pool()).await.unwrap();
    assert_eq!(enabled_guards(&db).await, guards);
    assert!(
        guards.split(',').all(|trigger| trigger.ends_with(":O")),
        "{guards}"
    );
    for table in &TABLES {
        check(&db, table).await;
    }
    check_list_indexes(&db).await;
    let blocked =
        "UPDATE documents SET locale = 'nl' WHERE id = '00000000-0000-0000-0000-000000000001'";
    let error = sqlx::query(blocked).execute(db.pool()).await.unwrap_err();
    assert!(error.to_string().contains("immutable"), "{error}");
    db.pool().close().await;
    admin(&format!("DROP DATABASE \"{name}\" WITH (FORCE)")).await;
}
