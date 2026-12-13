use db::Db;
use kernel::TenantId;
use sqlx::PgConnection;
use sqlx::types::Uuid;

pub const NO_PRIVILEGE: &str = "42501";
pub const RESTRICTED: &str = "23503";
pub const RAISED: &str = "P0001";

pub const FISCAL: [&str; 14] = [
    "audit_log",
    "bank_statements",
    "bank_transactions",
    "bank_matches",
    "inbox_documents",
    "peppol_transmissions",
    "peppol_transmission_events",
    "mail_messages",
    "mail_attachments",
    "mail_events",
    "import_runs",
    "import_refs",
    "payments",
    "documents",
];

pub struct Seed {
    pub org: Uuid,
    pub user: Uuid,
}

impl Seed {
    pub fn tenant(&self) -> TenantId {
        TenantId::from_uuid(self.org)
    }
}

pub async fn exec(conn: &mut PgConnection, sql: &str, binds: &[Uuid]) -> u64 {
    let mut query = sqlx::query(sql);
    for bind in binds {
        query = query.bind(*bind);
    }
    query.execute(conn).await.unwrap().rows_affected()
}

pub async fn id(conn: &mut PgConnection, sql: &str, binds: &[Uuid]) -> Uuid {
    let mut query = sqlx::query_scalar(sql);
    for bind in binds {
        query = query.bind(*bind);
    }
    query.fetch_one(conn).await.unwrap()
}

pub async fn org(conn: &mut PgConnection, slug: &str) -> Uuid {
    let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
    let query = sqlx::query_scalar(sql).bind(slug);
    query.fetch_one(conn).await.unwrap()
}

pub async fn user(conn: &mut PgConnection, org: Uuid, email: &str) -> Uuid {
    let sql = "INSERT INTO users (email, display_name) VALUES ($1, 'Fictional') RETURNING id";
    let user: Uuid = sqlx::query_scalar(sql)
        .bind(email)
        .fetch_one(&mut *conn)
        .await
        .unwrap();
    let sql = "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, 'owner')";
    exec(conn, sql, &[org, user]).await;
    user
}

pub async fn audit(conn: &mut PgConnection, org: Uuid, user: Option<Uuid>) {
    let sql = "INSERT INTO audit_log (organization_id, actor_user_id, actor_kind, command, \
               outcome, input) VALUES ($1, $2, 'human', 'probe.write', 'ok', '{}')";
    let query = sqlx::query(sql).bind(org).bind(user);
    query.execute(conn).await.unwrap();
}

pub async fn statement(conn: &mut PgConnection, org: Uuid, user: Uuid) -> Uuid {
    let sql = "INSERT INTO bank_statements (organization_id, account_iban, statement_ref, \
               file_sha256, imported_by) VALUES ($1, 'GB33BUKB20201555555555', 'S-1', \
               repeat('a', 64), $2) RETURNING id";
    id(conn, sql, &[org, user]).await
}

pub async fn inbox(conn: &mut PgConnection, org: Uuid) -> Uuid {
    let sql = "INSERT INTO inbox_documents (tenant_id, source, external_id, raw, raw_sha256, \
               status, fields_source) VALUES ($1, 'peppol', 'msg-1', '<Invoice/>', \
               sha256('<Invoice/>'), 'received', 'ubl') RETURNING id";
    id(conn, sql, &[org]).await
}

async fn document(conn: &mut PgConnection, org: Uuid) -> Uuid {
    let sql = "INSERT INTO clients (organization_id, kind, name) \
               VALUES ($1, 'company', 'Fictional Client') RETURNING id";
    let client = id(conn, sql, &[org]).await;
    let sql = "INSERT INTO documents (organization_id, kind, status, client_id, locale, number, \
               issue_date, seller, buyer, source_tax_exclusive, source_vat_total, source_payable) \
               VALUES ($1, 'invoice', 'imported', $2, 'nl', 'IMP-1', DATE '2026-01-05', \
               '{}', '{}', 100, 0, 100) RETURNING id";
    id(conn, sql, &[org, client]).await
}

async fn bank(conn: &mut PgConnection, org: Uuid, user: Uuid, document: Uuid) {
    let sql = "INSERT INTO payments (organization_id, document_id, amount, paid_on, method, \
               created_by) VALUES ($1, $2, 100, DATE '2026-01-06', 'bank_transfer', $3) \
               RETURNING id";
    let payment = id(conn, sql, &[org, document, user]).await;
    let statement = statement(conn, org, user).await;
    let sql = "INSERT INTO bank_transactions (organization_id, statement_id, position, \
               booking_date, amount) VALUES ($1, $2, 1, DATE '2026-01-06', 100) RETURNING id";
    let transaction = id(conn, sql, &[org, statement]).await;
    let sql = "INSERT INTO bank_matches (transaction_id, payment_id, organization_id) \
               VALUES ($1, $2, $3)";
    exec(conn, sql, &[transaction, payment, org]).await;
}

async fn outgoing(conn: &mut PgConnection, org: Uuid, user: Uuid, document: Uuid) {
    let sql = "INSERT INTO peppol_transmissions (tenant_id, document_id, receiver_scheme, \
               receiver_value, document_type, ubl_sha256, ubl, status) VALUES ($1, $2, '0106', \
               '87654321', 'invoice', sha256('<Invoice/>'), '<Invoice/>', 'queued') RETURNING id";
    let transmission = id(conn, sql, &[org, document]).await;
    let sql = "INSERT INTO peppol_transmission_events (tenant_id, transmission_id, attempt, \
               from_status, to_status) VALUES ($1, $2, 1, 'queued', 'failed')";
    exec(conn, sql, &[org, transmission]).await;
    let sql = "INSERT INTO mail_messages (tenant_id, document_id, to_addresses, subject, body, \
               ai_drafted, status, created_by) VALUES ($1, $2, ARRAY['bob@example.com'], \
               'Invoice', 'Fictional body', false, 'queued', $3) RETURNING id";
    let mail = id(conn, sql, &[org, document, user]).await;
    let sql = "INSERT INTO mail_attachments (mail_id, tenant_id, file_name, content_type, bytes, \
               sha256) VALUES ($1, $2, 'invoice.pdf', 'application/pdf', '\\x25', \
               sha256('\\x25'))";
    exec(conn, sql, &[mail, org]).await;
    let sql = "INSERT INTO mail_events (tenant_id, mail_id, attempt, from_status, to_status) \
               VALUES ($1, $2, 1, 'queued', 'failed')";
    exec(conn, sql, &[org, mail]).await;
}

async fn imports(conn: &mut PgConnection, org: Uuid, document: Uuid) {
    let sql = "INSERT INTO import_runs (organization_id, source, report) \
               VALUES ($1, 'manual', '{}')";
    exec(conn, sql, &[org]).await;
    let sql = "INSERT INTO import_refs (organization_id, source, record_kind, external_id, \
               target_id) VALUES ($1, 'manual', 'document', 'ext-1', $2)";
    exec(conn, sql, &[org, document]).await;
}

pub async fn seed(db: &Db, slug: &str) -> Seed {
    let mut tx = db.system_tx().await.unwrap();
    let conn = tx.conn();
    let org = org(conn, slug).await;
    let user = user(conn, org, &format!("{slug}@example.com")).await;
    audit(conn, org, Some(user)).await;
    let document = document(conn, org).await;
    bank(conn, org, user, document).await;
    inbox(conn, org).await;
    outgoing(conn, org, user, document).await;
    imports(conn, org, document).await;
    tx.commit().await.unwrap();
    Seed { org, user }
}

pub async fn attempt(
    db: &Db,
    tenant: Option<TenantId>,
    sql: &str,
) -> Result<u64, (String, String)> {
    let outcome = match tenant {
        Some(tenant) => {
            let mut tx = db.tenant_tx(tenant).await.unwrap();
            let outcome = sqlx::query(sql).execute(tx.conn()).await;
            tx.rollback().await.unwrap();
            outcome
        }
        None => {
            let mut tx = db.system_tx().await.unwrap();
            let outcome = sqlx::query(sql).execute(tx.conn()).await;
            tx.rollback().await.unwrap();
            outcome
        }
    };
    outcome.map(|done| done.rows_affected()).map_err(|error| {
        let db_error = error.as_database_error().unwrap();
        let code = db_error.code().unwrap().to_string();
        (code, db_error.message().to_string())
    })
}

pub async fn counts(db: &Db) -> Vec<i64> {
    let mut found = Vec::new();
    for table in FISCAL {
        let sql = format!("SELECT count(*) FROM {table}");
        let count = sqlx::query_scalar(&sql).fetch_one(db.pool()).await.unwrap();
        found.push(count);
    }
    found
}
