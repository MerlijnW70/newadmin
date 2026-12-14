use commands::{Command, execute};
use db::{Db, TestDb};
use kernel::Code;
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use payments::RecordPayment;
use sqlx::types::Uuid;

pub struct World {
    pub test_db: TestDb,
    pub org: TenantId,
    pub other: TenantId,
    pub user: UserId,
    pub numbers: u32,
}

impl World {
    pub async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let mut orgs = Vec::new();
        for slug in ["alpha", "beta"] {
            let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
            let org: Uuid = sqlx::query_scalar(sql)
                .bind(slug)
                .fetch_one(pool)
                .await
                .unwrap();
            let sql = "INSERT INTO clients (organization_id, kind, name) \
                       VALUES ($1, 'company', 'Fictional Buyer BV')";
            sqlx::query(sql).bind(org).execute(pool).await.unwrap();
            orgs.push(TenantId::from_uuid(org));
        }
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            test_db,
            org: orgs[0],
            other: orgs[1],
            user: UserId::from_uuid(user),
            numbers: 0,
        }
    }

    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub async fn document_in(&mut self, org: TenantId, kind: &str, status: &str) -> Uuid {
        self.numbers += 1;
        let number = format!("F-{:04}", self.numbers);
        let mut tx = self.db().pool().begin().await.unwrap();
        let sql = "INSERT INTO documents (organization_id, kind, status, client_id, locale) \
                   SELECT $1, $2, 'draft', id, 'nl' \
                   FROM clients WHERE organization_id = $1 RETURNING id";
        let id: Uuid = sqlx::query_scalar(sql)
            .bind(org.as_uuid())
            .bind(kind)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        let sql = "INSERT INTO document_lines (organization_id, document_id, position, \
                   description, quantity, unit, unit_price, vat_category, vat_basis_points) \
                   VALUES ($1, $2, 1, 'Fictional design', 1, 'piece', 100, 'S', 2100)";
        let query = sqlx::query(sql).bind(org.as_uuid()).bind(id);
        query.execute(&mut *tx).await.unwrap();
        if status != "draft" {
            let frozen = documents::freeze(&mut tx, id).await.unwrap();
            let sql = "UPDATE documents SET status = $2, number = $3, \
                       issue_date = DATE '2026-03-01', seller = '{}'::jsonb, \
                       buyer = '{}'::jsonb, frozen_totals = $4 WHERE id = $1";
            let query = sqlx::query(sql).bind(id).bind(status).bind(&number);
            let query = query.bind(frozen);
            query.execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
        id
    }

    pub async fn invoice(&mut self) -> Uuid {
        self.document_in(self.org, "invoice", "issued").await
    }

    pub async fn run_as<C: Command>(&self, org: TenantId, role: R, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, org, role, cmd).await
    }

    pub async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        self.run_as(self.org, R::Owner, cmd).await
    }

    pub async fn linked(&self, payment: Uuid, amount: &str) -> Uuid {
        let sql = "WITH statement AS (INSERT INTO bank_statements (organization_id, \
                   account_iban, statement_ref, file_sha256, imported_by) \
                   VALUES ($1, 'BE68539007547034', left($3::text, 35), repeat('a', 64), $2) \
                   RETURNING id), \
                   tx AS (INSERT INTO bank_transactions (organization_id, statement_id, \
                   position, booking_date, amount, status, decided_by, decided_at) \
                   SELECT $1, id, 1, DATE '2026-01-15', $4::numeric, 'matched', $2, now() \
                   FROM statement RETURNING id), \
                   link AS (INSERT INTO bank_matches (transaction_id, payment_id, \
                   organization_id) SELECT id, $3, $1 FROM tx) \
                   SELECT id FROM tx";
        let query = sqlx::query_scalar(sql)
            .bind(self.org.as_uuid())
            .bind(self.user.as_uuid())
            .bind(payment)
            .bind(amount);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    pub async fn day(&self, offset: i32) -> String {
        let sql = "SELECT to_char((now() AT TIME ZONE 'Europe/Amsterdam')::date + $1, \
                   'YYYY-MM-DD')";
        let query = sqlx::query_scalar(sql).bind(offset);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    pub async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

pub fn record(document_id: Uuid, amount: &str) -> RecordPayment {
    RecordPayment {
        document_id,
        amount: amount.into(),
        paid_on: "2026-01-15".into(),
        method: "bank_transfer".into(),
        reference: None,
        note: None,
    }
}

pub fn fields<T: std::fmt::Debug>(result: AppResult<T>) -> Vec<(String, &'static str)> {
    let Err(AppError::Validation { fields }) = result else {
        panic!("expected Err(AppError::Validation), got {result:?}")
    };
    fields
        .into_iter()
        .map(|f| (f.field, f.code.as_str()))
        .collect()
}

pub fn one(field: &str, code: Code) -> Vec<(String, &'static str)> {
    vec![(field.to_string(), code.as_str())]
}
