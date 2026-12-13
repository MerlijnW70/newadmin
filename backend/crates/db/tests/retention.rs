#![cfg(test)]

pub mod support;

use db::{Db, TestDb};
use sqlx::types::Uuid;
use support::{FISCAL, NO_PRIVILEGE, RAISED, RESTRICTED, attempt, audit, counts, seed};

const RESTRICTED_KEYS: [&str; 22] = [
    "audit_log_actor_user_id_fkey",
    "audit_log_organization_id_fkey",
    "bank_matches_organization_id_fkey",
    "bank_statements_imported_by_fkey",
    "bank_statements_organization_id_fkey",
    "bank_transactions_organization_id_fkey",
    "documents_organization_id_fkey",
    "import_refs_organization_id_fkey",
    "inbox_documents_fields_by_fkey",
    "inbox_documents_tenant_id_fkey",
    "inbox_documents_uploaded_by_fkey",
    "mail_attachments_tenant_id_fkey",
    "mail_events_tenant_id_fkey",
    "mail_messages_created_by_fkey",
    "mail_messages_tenant_id_fkey",
    "payments_created_by_fkey",
    "payments_organization_id_fkey",
    "payments_voided_by_fkey",
    "peppol_transmission_events_tenant_id_fkey",
    "peppol_transmissions_tenant_id_fkey",
    "reminders_decided_by_fkey",
    "reminders_tenant_id_fkey",
];

async fn refused_everywhere(db: &Db, seed: &support::Seed, sql: &str, tenant_code: &str) {
    let (code, message) = attempt(db, Some(seed.tenant()), sql).await.unwrap_err();
    assert_eq!(code, tenant_code, "{sql}: {message}");
    let (code, message) = attempt(db, None, sql).await.unwrap_err();
    assert_eq!(code, RAISED, "{sql}: {message}");
    assert!(message.starts_with("immutable: "), "{sql}: {message}");
}

async fn delete_org(db: &Db, org: Uuid) -> Result<u64, (String, String)> {
    let sql = format!("DELETE FROM organizations WHERE id = '{org}'");
    attempt(db, None, &sql).await
}

#[tokio::test]
async fn e1_tenant_cannot_delete_organizations_or_users() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let s = seed(db, "acme").await;
    for sql in ["DELETE FROM organizations", "DELETE FROM users"] {
        let (code, message) = attempt(db, Some(s.tenant()), sql).await.unwrap_err();
        assert_eq!(code, NO_PRIVILEGE, "{sql}: {message}");
    }
    let sql = "UPDATE organizations SET name = 'Renamed'";
    assert_eq!(attempt(db, Some(s.tenant()), sql).await, Ok(1));
    let sql = "DELETE FROM memberships";
    assert_eq!(attempt(db, Some(s.tenant()), sql).await, Ok(1));
    let sql = "SELECT cmd::text, qual, with_check FROM pg_policies \
               WHERE tablename = 'organizations' ORDER BY cmd";
    let policies: Vec<(String, Option<String>, Option<String>)> =
        sqlx::query_as(sql).fetch_all(db.pool()).await.unwrap();
    let tenant = "(id = (NULLIF(current_setting('app.tenant_id'::text, true), ''::text))::uuid)";
    let commands: Vec<&str> = policies.iter().map(|p| p.0.as_str()).collect();
    assert_eq!(commands, ["INSERT", "SELECT", "UPDATE"]);
    assert_eq!(
        (policies[0].1.as_deref(), policies[0].2.as_deref()),
        (None, Some(tenant))
    );
    assert_eq!(
        (policies[1].1.as_deref(), policies[1].2.as_deref()),
        (Some(tenant), None)
    );
    let update = (policies[2].1.as_deref(), policies[2].2.as_deref());
    assert_eq!(update, (Some(tenant), Some(tenant)));
    let sql = "SELECT has_table_privilege('app_tenant', t, 'DELETE') FROM \
               unnest(ARRAY['organizations', 'users', 'memberships']) AS t";
    let rights: Vec<bool> = sqlx::query_scalar(sql).fetch_all(db.pool()).await.unwrap();
    assert_eq!(rights, [false, false, true]);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e1_system_delete_of_an_organization_with_fiscal_rows_is_refused() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let mut tx = db.system_tx().await.unwrap();
    let with_audit = support::org(tx.conn(), "with-audit").await;
    audit(tx.conn(), with_audit, None).await;
    let with_statement = support::org(tx.conn(), "with-statement").await;
    let user = support::user(tx.conn(), with_statement, "bea@example.com").await;
    support::statement(tx.conn(), with_statement, user).await;
    let with_inbox = support::org(tx.conn(), "with-inbox").await;
    support::inbox(tx.conn(), with_inbox).await;
    let bare = support::org(tx.conn(), "bare").await;
    tx.commit().await.unwrap();
    let full = seed(db, "acme").await;
    let before = counts(db).await;
    let expected = [
        (with_audit, "audit_log_organization_id_fkey"),
        (with_statement, "bank_statements_organization_id_fkey"),
        (with_inbox, "inbox_documents_tenant_id_fkey"),
    ];
    for (org, key) in expected {
        let (code, message) = delete_org(db, org).await.unwrap_err();
        assert_eq!(code, RESTRICTED, "{message}");
        assert!(message.contains(key), "{message}");
    }
    let (code, _) = delete_org(db, full.org).await.unwrap_err();
    assert_eq!(code, RESTRICTED);
    assert_eq!(delete_org(db, bare).await, Ok(1));
    let sql = "SELECT count(*) FROM organizations";
    let left: i64 = sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap();
    assert_eq!(left, 5);
    let sql = "SELECT count(*) FROM memberships";
    let members: i64 = sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap();
    assert_eq!(members, 2);
    assert_eq!(counts(db).await, before);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_audit_log_cannot_be_updated_or_deleted_by_any_role() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let s = seed(db, "acme").await;
    for sql in [
        "UPDATE audit_log SET outcome = 'denied'",
        "UPDATE audit_log SET created_at = created_at",
        "DELETE FROM audit_log",
    ] {
        refused_everywhere(db, &s, sql, NO_PRIVILEGE).await;
    }
    let sql = "SELECT outcome FROM audit_log";
    let outcome: String = sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap();
    assert_eq!(outcome, "ok");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_an_audited_user_cannot_be_deleted() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let s = seed(db, "acme").await;
    let mut tx = db.system_tx().await.unwrap();
    let actor = support::user(tx.conn(), s.org, "cas@example.com").await;
    audit(tx.conn(), s.org, Some(actor)).await;
    let idle = support::user(tx.conn(), s.org, "dee@example.com").await;
    tx.commit().await.unwrap();
    let sql = format!("DELETE FROM users WHERE id = '{actor}'");
    let (code, message) = attempt(db, Some(s.tenant()), &sql).await.unwrap_err();
    assert_eq!(code, NO_PRIVILEGE, "{message}");
    let (code, message) = attempt(db, None, &sql).await.unwrap_err();
    assert_eq!(code, RESTRICTED, "{message}");
    assert!(
        message.contains("audit_log_actor_user_id_fkey"),
        "{message}"
    );
    let sql = format!("DELETE FROM users WHERE id = '{}'", s.user);
    let (code, _) = attempt(db, None, &sql).await.unwrap_err();
    assert_eq!(code, RESTRICTED);
    let sql = format!("DELETE FROM users WHERE id = '{idle}'");
    assert_eq!(attempt(db, None, &sql).await, Ok(1));
    let sql = "SELECT count(*) FROM audit_log WHERE actor_user_id = $1";
    let kept: i64 = sqlx::query_scalar(sql)
        .bind(actor)
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(kept, 1);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_fiscal_tables_refuse_blocked_statements_for_every_role() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let s = seed(db, "acme").await;
    let before = counts(db).await;
    for sql in [
        "UPDATE bank_statements SET statement_ref = 'S-2'",
        "DELETE FROM bank_statements",
        "UPDATE bank_matches SET organization_id = organization_id",
        "DELETE FROM bank_matches",
        "DELETE FROM bank_transactions",
        "DELETE FROM inbox_documents",
        "DELETE FROM peppol_transmissions",
        "DELETE FROM peppol_transmission_events",
        "DELETE FROM mail_messages",
        "DELETE FROM mail_attachments",
        "DELETE FROM mail_events",
        "UPDATE import_runs SET source = 'manual'",
        "DELETE FROM import_runs",
        "UPDATE import_refs SET external_id = 'ext-2'",
        "DELETE FROM import_refs",
    ] {
        refused_everywhere(db, &s, sql, NO_PRIVILEGE).await;
    }
    assert_eq!(counts(db).await, before);
    let decide = format!(
        "UPDATE bank_transactions SET status = 'ignored', ignore_reason = 'Fictional', \
         decided_by = '{}', decided_at = now()",
        s.user
    );
    let allowed = [
        decide.as_str(),
        "UPDATE peppol_transmissions SET status = 'failed', error_code = 'peppol_disabled'",
        "UPDATE mail_messages SET status = 'failed', error_code = 'smtp_failed'",
        "UPDATE peppol_transmission_events SET error_code = 'x'",
    ];
    for sql in &allowed[..3] {
        assert_eq!(attempt(db, Some(s.tenant()), sql).await, Ok(1), "{sql}");
        assert_eq!(attempt(db, None, sql).await, Ok(1), "{sql}");
    }
    assert_eq!(attempt(db, None, allowed[3]).await, Ok(1));
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_inbox_documents_keep_their_received_content() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let s = seed(db, "acme").await;
    for change in [
        "raw = '<Other/>'",
        "raw_sha256 = sha256('<Other/>')",
        "file = '\\x25'",
        "content_type = 'application/pdf'",
        "file_name = 'other.pdf'",
        "source = 'upload'",
        "external_id = 'msg-2'",
        "sender_scheme = '0106'",
        "sender_value = '12345678'",
    ] {
        let sql = format!("UPDATE inbox_documents SET {change}");
        refused_everywhere(db, &s, &sql, NO_PRIVILEGE).await;
    }
    let sql = "UPDATE inbox_documents SET raw = raw, external_id = external_id";
    assert_eq!(attempt(db, None, sql).await, Ok(1));
    let sql = "UPDATE inbox_documents SET number = 'N-1', fields_source = 'manual', \
               fields_at = now()";
    assert_eq!(attempt(db, Some(s.tenant()), sql).await, Ok(1));
    assert_eq!(attempt(db, None, sql).await, Ok(1));
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r2_fiscal_keys_restrict_and_other_keys_keep_cascading() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let sql = "SELECT conname::text, conrelid::regclass::text, confdeltype::text \
               FROM pg_constraint WHERE contype = 'f' \
               AND confrelid IN ('organizations'::regclass, 'users'::regclass) ORDER BY conname";
    let keys: Vec<(String, String, String)> =
        sqlx::query_as(sql).fetch_all(db.pool()).await.unwrap();
    let restricted: Vec<&str> = keys
        .iter()
        .filter(|k| k.2 == "r")
        .map(|k| k.0.as_str())
        .collect();
    assert_eq!(restricted, RESTRICTED_KEYS);
    let fiscal = |table: &str| FISCAL.contains(&table) || table == "reminders";
    assert!(keys.iter().filter(|k| fiscal(&k.1)).all(|k| k.2 == "r"));
    let cascading: Vec<&str> = keys
        .iter()
        .filter(|k| k.2 == "c")
        .map(|k| k.1.as_str())
        .collect();
    for table in [
        "memberships",
        "sessions",
        "outbox_events",
        "idempotency_keys",
    ] {
        assert!(cascading.contains(&table), "{table}");
    }
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e4_every_fiscal_table_still_accepts_new_rows() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let s = seed(db, "acme").await;
    assert_eq!(counts(db).await, vec![1; FISCAL.len()]);
    let sql = format!(
        "INSERT INTO audit_log (organization_id, actor_user_id, actor_kind, command, outcome, \
         input) VALUES ('{}', '{}', 'human', 'probe.write', 'ok', '{{}}')",
        s.org, s.user
    );
    assert_eq!(attempt(db, Some(s.tenant()), &sql).await, Ok(1));
    test_db.drop_db().await.unwrap();
}
