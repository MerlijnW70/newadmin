use bank::ImportStatement;
use commands::{Command, execute};
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppResult, MembershipRole, TenantId, UserId};
use sqlx::PgConnection;
use sqlx::types::Uuid;

pub const ACCOUNT: &str = "BE68539007547034";
pub const PAYER: &str = "DE89370400440532013000";
pub const PAYEE: &str = "FR1420041010050500013M02606";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    V02,
    V08,
}

impl Version {
    pub fn namespace(self) -> &'static str {
        match self {
            Version::V02 => "urn:iso:std:iso:20022:tech:xsd:camt.053.001.02",
            Version::V08 => "urn:iso:std:iso:20022:tech:xsd:camt.053.001.08",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Tx {
    pub amount: Option<String>,
    pub indicator: Option<String>,
    pub end_to_end: Option<String>,
    pub bank_ref: Option<String>,
    pub unstructured: Vec<String>,
    pub structured: Option<String>,
    pub debtor: Option<(String, String)>,
    pub creditor: Option<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub amount: Option<String>,
    pub currency: String,
    pub indicator: String,
    pub booking: String,
    pub value: Option<String>,
    pub bank_ref: Option<String>,
    pub details: Vec<Tx>,
}

#[derive(Debug, Clone)]
pub struct Balance {
    pub code: String,
    pub amount: String,
    pub indicator: String,
    pub currency: String,
}

#[derive(Debug, Clone)]
pub struct Statement {
    pub id: String,
    pub iban: String,
    pub period: Option<(String, String)>,
    pub balances: Vec<Balance>,
    pub entries: Vec<Entry>,
}

pub fn credit(amount: &str) -> Entry {
    Entry {
        amount: Some(amount.into()),
        currency: "EUR".into(),
        indicator: "CRDT".into(),
        booking: "<Dt>2026-01-15</Dt>".into(),
        value: Some("2026-01-16".into()),
        bank_ref: Some("BANKREF-1".into()),
        details: Vec::new(),
    }
}

pub fn debit(amount: &str) -> Entry {
    Entry {
        indicator: "DBIT".into(),
        ..credit(amount)
    }
}

pub fn with_tx(entry: Entry, tx: Tx) -> Entry {
    let mut entry = entry;
    entry.details.push(tx);
    entry
}

pub fn paying(remittance: &str) -> Tx {
    Tx {
        end_to_end: Some("E2E-0001".into()),
        unstructured: vec![remittance.into()],
        debtor: Some(("Fictional Bakery BV".into(), PAYER.into())),
        creditor: Some(("Fictional Owner".into(), ACCOUNT.into())),
        ..Tx::default()
    }
}

pub fn balance(code: &str, amount: &str, indicator: &str) -> Balance {
    Balance {
        code: code.into(),
        amount: amount.into(),
        indicator: indicator.into(),
        currency: "EUR".into(),
    }
}

pub fn statement(id: &str, entries: Vec<Entry>) -> Statement {
    Statement {
        id: id.into(),
        iban: ACCOUNT.into(),
        period: Some((
            "2026-01-01T00:00:00+01:00".into(),
            "2026-01-31T23:59:59+01:00".into(),
        )),
        balances: Vec::new(),
        entries,
    }
}

fn tag(name: &str, value: &str) -> String {
    format!("<{name}>{value}</{name}>")
}

fn party(version: Version, role: &str, (name, iban): &(String, String)) -> String {
    let name = tag("Nm", name);
    let name = match version {
        Version::V02 => name,
        Version::V08 => tag("Pty", &name),
    };
    let account = tag("Id", &tag("IBAN", iban));
    format!(
        "{}{}",
        tag(role, &name),
        tag(&format!("{role}Acct"), &account)
    )
}

fn amount(version: Version, value: &str) -> String {
    let amount = format!("<Amt Ccy=\"EUR\">{value}</Amt>");
    match version {
        Version::V02 => tag("AmtDtls", &tag("TxAmt", &amount)),
        Version::V08 => amount,
    }
}

fn details(version: Version, tx: &Tx) -> String {
    let mut out = String::new();
    let mut refs = String::new();
    if let Some(bank_ref) = &tx.bank_ref {
        refs.push_str(&tag("AcctSvcrRef", bank_ref));
    }
    if let Some(id) = &tx.end_to_end {
        refs.push_str(&tag("EndToEndId", id));
    }
    out.push_str(&tag("Refs", &refs));
    if let Some(value) = &tx.amount {
        out.push_str(&amount(version, value));
    }
    if let Some(indicator) = &tx.indicator {
        out.push_str(&tag("CdtDbtInd", indicator));
    }
    let mut parties = String::new();
    if let Some(debtor) = &tx.debtor {
        parties.push_str(&party(version, "Dbtr", debtor));
    }
    if let Some(creditor) = &tx.creditor {
        parties.push_str(&party(version, "Cdtr", creditor));
    }
    out.push_str(&tag("RltdPties", &parties));
    let mut remittance: String = tx.unstructured.iter().map(|u| tag("Ustrd", u)).collect();
    if let Some(reference) = &tx.structured {
        let inner = tag("CdtrRefInf", &tag("Ref", reference));
        remittance.push_str(&tag("Strd", &inner));
    }
    out.push_str(&tag("RmtInf", &remittance));
    tag("TxDtls", &out)
}

fn entry(version: Version, entry: &Entry) -> String {
    let mut out = String::new();
    if let Some(value) = &entry.amount {
        let currency = &entry.currency;
        out.push_str(&format!("<Amt Ccy=\"{currency}\">{value}</Amt>"));
    }
    out.push_str(&tag("CdtDbtInd", &entry.indicator));
    out.push_str(&tag("Sts", "BOOK"));
    out.push_str(&tag("BookgDt", &entry.booking));
    if let Some(value) = &entry.value {
        out.push_str(&tag("ValDt", &tag("Dt", value)));
    }
    if let Some(bank_ref) = &entry.bank_ref {
        out.push_str(&tag("AcctSvcrRef", bank_ref));
    }
    if !entry.details.is_empty() {
        let inner: String = entry
            .details
            .iter()
            .map(|tx| details(version, tx))
            .collect();
        out.push_str(&tag("NtryDtls", &inner));
    }
    tag("Ntry", &out)
}

fn balance_xml(balance: &Balance) -> String {
    let kind = tag("Tp", &tag("CdOrPrtry", &tag("Cd", &balance.code)));
    let currency = &balance.currency;
    let value = &balance.amount;
    let amount = format!("<Amt Ccy=\"{currency}\">{value}</Amt>");
    let inner = format!(
        "{kind}{amount}{}{}",
        tag("CdtDbtInd", &balance.indicator),
        tag("Dt", &tag("Dt", "2026-01-31"))
    );
    tag("Bal", &inner)
}

fn statement_xml(version: Version, statement: &Statement) -> String {
    let mut out = tag("Id", &statement.id);
    out.push_str(&tag("CreDtTm", "2026-02-01T06:00:00"));
    let account = tag("Id", &tag("IBAN", &statement.iban));
    out.push_str(&tag("Acct", &format!("{account}{}", tag("Ccy", "EUR"))));
    if let Some((from, to)) = &statement.period {
        let period = format!("{}{}", tag("FrDtTm", from), tag("ToDtTm", to));
        out.push_str(&tag("FrToDt", &period));
    }
    for balance in &statement.balances {
        out.push_str(&balance_xml(balance));
    }
    for item in &statement.entries {
        out.push_str(&entry(version, item));
    }
    tag("Stmt", &out)
}

pub fn document_in(namespace: &str, version: Version, statements: &[Statement]) -> String {
    let header = tag("GrpHdr", &tag("MsgId", "MSG-0001"));
    let body: String = statements
        .iter()
        .map(|s| statement_xml(version, s))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <Document xmlns=\"{namespace}\"><BkToCstmrStmt>{header}{body}</BkToCstmrStmt></Document>"
    )
}

pub fn document(version: Version, statements: &[Statement]) -> String {
    document_in(version.namespace(), version, statements)
}

pub struct World {
    pub test_db: TestDb,
    pub org: TenantId,
    pub other: TenantId,
    pub user: UserId,
    pub clients: Vec<Uuid>,
}

impl World {
    pub async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let mut orgs = Vec::new();
        for slug in ["alpha", "beta"] {
            let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
            let id: Uuid = sqlx::query_scalar(sql)
                .bind(slug)
                .fetch_one(pool)
                .await
                .unwrap();
            orgs.push(id);
        }
        let mut clients = Vec::new();
        for (org, name) in [
            (orgs[0], "Fictional Bakery B.V."),
            (orgs[0], "Fictional Studio"),
            (orgs[1], "Fictional Other BV"),
        ] {
            let sql = "INSERT INTO clients (organization_id, kind, name) \
                       VALUES ($1, 'company', $2) RETURNING id";
            let query = sqlx::query_scalar(sql).bind(org).bind(name);
            clients.push(query.fetch_one(pool).await.unwrap());
        }
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            test_db,
            org: TenantId::from_uuid(orgs[0]),
            other: TenantId::from_uuid(orgs[1]),
            user: UserId::from_uuid(user),
            clients,
        }
    }

    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub fn actor(&self) -> Actor {
        Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        }
    }

    pub async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        execute(
            self.db(),
            self.actor(),
            self.org,
            MembershipRole::Owner,
            cmd,
        )
        .await
    }

    pub async fn import(&self, xml: &str) -> AppResult<bank::ImportedStatements> {
        self.run(ImportStatement::from_bytes(xml.as_bytes())).await
    }

    async fn line(conn: &mut PgConnection, id: Uuid, price: &str) {
        let sql = "INSERT INTO document_lines (organization_id, document_id, position, \
                   description, quantity, unit, unit_price, vat_category, vat_basis_points) \
                   SELECT organization_id, id, 1, 'Fictional work', 1, 'piece', $2::numeric, \
                   'S', 2100 FROM documents WHERE id = $1";
        let query = sqlx::query(sql).bind(id).bind(price);
        query.execute(conn).await.unwrap();
    }

    async fn finalize(conn: &mut PgConnection, id: Uuid, number: &str) {
        let frozen = documents::freeze(&mut *conn, id).await.unwrap();
        let sql = "UPDATE documents SET status = 'issued', number = $2, \
                   issue_date = DATE '2026-01-05', seller = '{}'::jsonb, buyer = '{}'::jsonb, \
                   frozen_totals = $3 WHERE id = $1";
        let query = sqlx::query(sql).bind(id).bind(number).bind(frozen);
        query.execute(conn).await.unwrap();
    }

    pub async fn invoice(&self, client: usize, number: &str, price: &str) -> Uuid {
        let mut tx = self.db().pool().begin().await.unwrap();
        let sql = "INSERT INTO documents (organization_id, kind, client_id, locale, due_date) \
                   SELECT organization_id, 'invoice', id, 'nl', DATE '2026-02-01' \
                   FROM clients WHERE id = $1 RETURNING id";
        let query = sqlx::query_scalar(sql).bind(self.clients[client]);
        let id: Uuid = query.fetch_one(&mut *tx).await.unwrap();
        Self::line(&mut tx, id, price).await;
        Self::finalize(&mut tx, id, number).await;
        tx.commit().await.unwrap();
        id
    }

    pub async fn imported(&self, client: usize, number: &str, payable: &str) -> Uuid {
        let sql = "INSERT INTO documents (organization_id, kind, status, client_id, locale, \
                   number, issue_date, seller, buyer, source_tax_exclusive, source_vat_total, \
                   source_payable) \
                   SELECT organization_id, 'invoice', 'imported', id, 'nl', $2, \
                   DATE '2026-01-05', '{}'::jsonb, '{}'::jsonb, $3::numeric, 0, $3::numeric \
                   FROM clients WHERE id = $1 RETURNING id";
        let query = sqlx::query_scalar(sql)
            .bind(self.clients[client])
            .bind(number)
            .bind(payable);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    pub async fn credit(&self, invoice: Uuid, number: &str, price: &str) -> Uuid {
        let mut tx = self.db().pool().begin().await.unwrap();
        let sql = "INSERT INTO documents (organization_id, kind, client_id, locale, \
                   related_document_id, relation) \
                   SELECT organization_id, 'credit_note', client_id, 'nl', id, 'credits' \
                   FROM documents WHERE id = $1 RETURNING id";
        let query = sqlx::query_scalar(sql).bind(invoice);
        let id: Uuid = query.fetch_one(&mut *tx).await.unwrap();
        Self::line(&mut tx, id, price).await;
        Self::finalize(&mut tx, id, number).await;
        tx.commit().await.unwrap();
        id
    }

    pub async fn pay(&self, document_id: Uuid, amount: &str) -> payments::Payment {
        let record = payments::RecordPayment {
            document_id,
            amount: amount.into(),
            paid_on: "2026-01-10".into(),
            method: "bank_transfer".into(),
            reference: None,
            note: None,
        };
        self.run(record).await.unwrap()
    }

    pub async fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        sqlx::query_scalar(&sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    pub async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}
