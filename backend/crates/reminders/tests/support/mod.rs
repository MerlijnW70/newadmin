use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat};
use invoicing::{CreditInvoice, IssueInvoice};
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, TenantId, UserId};
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use payments::RecordPayment;
use reminders::{PolicyInput, ReminderPolicy, UpdatePolicy, get_policy};
use serde_json::json;
use sqlx::types::Json;
use uuid::Uuid;

pub fn s(value: &str) -> Option<String> {
    Some(value.to_string())
}

pub struct World {
    pub test_db: TestDb,
    pub org: TenantId,
    pub other: TenantId,
    pub user: UserId,
    pub company: Uuid,
    pub person: Uuid,
    pub silent: Uuid,
    pub stranger: Uuid,
}

async fn insert_id(db: &Db, sql: &str, binds: &[&str]) -> Uuid {
    let mut query = sqlx::query_scalar(sql);
    for bind in binds {
        query = query.bind(*bind);
    }
    query.fetch_one(db.pool()).await.unwrap()
}

async fn client(db: &Db, org: Uuid, kind: &str, name: &str, email: Option<&str>) -> Uuid {
    let sql = "INSERT INTO clients (organization_id, kind, name, email, payment_term_days) \
               VALUES ($1, $2, $3, $4, 0) RETURNING id";
    sqlx::query_scalar(sql)
        .bind(org)
        .bind(kind)
        .bind(name)
        .bind(email)
        .fetch_one(db.pool())
        .await
        .unwrap()
}

impl World {
    pub async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db();
        let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $2) RETURNING id";
        let org = insert_id(db, sql, &["Alpha", "alpha"]).await;
        let other = insert_id(db, sql, &["Beta", "beta"]).await;
        let sql = "INSERT INTO users (email, display_name) VALUES ($1, $2) RETURNING id";
        let user = insert_id(db, sql, &["owner@example.com", "Owner"]).await;
        let sql = "INSERT INTO memberships (organization_id, user_id, role) \
                   VALUES ($1, $2, 'owner')";
        let query = sqlx::query(sql).bind(org).bind(user);
        query.execute(db.pool()).await.unwrap();
        let company = client(
            db,
            org,
            "company",
            "Fictional Buyer BV",
            Some("buyer@example.com"),
        )
        .await;
        let person = client(db, org, "person", "Fictional Person", Some("p@example.com")).await;
        let silent = client(db, org, "company", "Fictional Silent BV", None).await;
        let stranger = client(
            db,
            other,
            "company",
            "Fictional Other BV",
            Some("o@example.com"),
        )
        .await;
        let world = World {
            test_db,
            org: TenantId::from_uuid(org),
            other: TenantId::from_uuid(other),
            user: UserId::from_uuid(user),
            company,
            person,
            silent,
            stranger,
        };
        for tenant in [world.org, world.other] {
            world.profile(tenant).await;
        }
        world
    }

    async fn profile(&self, tenant: TenantId) {
        let version = get_profile(self.db(), tenant).await.unwrap().version;
        let profile = ProfileInput {
            legal_name: s("Fictional Seller BV"),
            address: ProfileAddressInput {
                street: s("Teststraat 1"),
                postal_code: s("1234 AB"),
                city: s("Teststad"),
                country_code: s("NL"),
            },
            vat_number: s("NL123456789B01"),
            coc_number: s("12345678"),
            iban: s("BE68539007547034"),
            email: s("office@example.com"),
            ..ProfileInput::default()
        };
        let update = UpdateProfile {
            expected_version: version,
            profile,
        };
        let actor = self.actor(ActorKind::Human);
        execute(self.db(), actor, tenant, R::Owner, update)
            .await
            .unwrap();
    }

    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub fn actor(&self, kind: ActorKind) -> Actor {
        Actor {
            user_id: self.user,
            kind,
        }
    }

    pub async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        self.run_in(self.org, cmd).await
    }

    pub async fn run_in<C: Command>(&self, tenant: TenantId, cmd: C) -> AppResult<C::Output> {
        let actor = self.actor(ActorKind::Human);
        execute(self.db(), actor, tenant, R::Owner, cmd).await
    }

    pub async fn date(&self, days_ago: i32) -> String {
        let sql = "SELECT to_char((now() AT TIME ZONE 'Europe/Amsterdam')::date - $1, \
                   'YYYY-MM-DD')";
        let query = sqlx::query_scalar(sql).bind(days_ago);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    pub async fn draft(&self, tenant: TenantId, client: Uuid, locale: &str) -> Document {
        let header = HeaderInput {
            client_id: client,
            locale: s(locale),
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
        };
        let create = CreateDocument {
            kind: "invoice".into(),
            header,
        };
        let document = self.run_in(tenant, create).await.unwrap();
        let line = LineInput {
            description: "Fictional design".into(),
            quantity: "1".into(),
            unit: "hour".into(),
            unit_price: "80.00".into(),
            vat: LineVat {
                category: "S".into(),
                basis_points: 2100,
            },
            kind: None,
            optional: None,
            tiers: None,
        };
        let add = AddLine {
            id: document.id,
            expected_version: document.version,
            line,
            position: None,
        };
        self.run_in(tenant, add).await.unwrap()
    }

    pub async fn overdue_in(&self, tenant: TenantId, client: Uuid, days: i32) -> Document {
        let draft = self.draft(tenant, client, "nl").await;
        let issue = IssueInvoice {
            id: draft.id,
            expected_version: draft.version,
            issue_date: Some(self.date(days).await),
        };
        self.run_in(tenant, issue).await.unwrap()
    }

    pub async fn overdue(&self, client: Uuid, days: i32) -> Document {
        self.overdue_in(self.org, client, days).await
    }

    pub async fn pay(&self, document: &Document, amount: &str) {
        let payment = RecordPayment {
            document_id: document.id,
            amount: amount.into(),
            paid_on: self.date(0).await,
            method: "bank_transfer".into(),
            reference: None,
            note: None,
        };
        self.run(payment).await.unwrap();
    }

    pub async fn credit(&self, document: &Document) {
        let credit = CreditInvoice {
            id: document.id,
            expected_version: document.version,
        };
        let draft = self.run(credit).await.unwrap();
        let issue = IssueInvoice {
            id: draft.id,
            expected_version: draft.version,
            issue_date: None,
        };
        self.run(issue).await.unwrap();
    }

    pub async fn imported(&self, number: &str, days: i32) -> Uuid {
        let mut tx = self.db().pool().begin().await.unwrap();
        let sql = "INSERT INTO documents (organization_id, kind, status, client_id, locale, \
                   due_date) \
                   SELECT organization_id, 'invoice', 'draft', id, 'nl', \
                   (now() AT TIME ZONE 'Europe/Amsterdam')::date - $2 \
                   FROM clients WHERE id = $1 RETURNING id";
        let address = json!({ "street": null, "postal_code": null, "city": null,
            "country_code": "NL" });
        let seller = json!({ "legal_name": "Fictional Seller BV", "address": address,
            "vat_number": null, "coc_number": "12345678", "iban": "BE68 5390 0754 7034",
            "bic": null, "email": null, "phone": null, "website": null });
        let buyer = json!({ "name": "Fictional Buyer BV", "kind": "company",
            "address": address, "vat_number": null, "coc_number": null, "email": null });
        let query = sqlx::query_scalar(sql).bind(self.company).bind(days);
        let id: Uuid = query.fetch_one(&mut *tx).await.unwrap();
        let sql = "INSERT INTO document_lines (organization_id, document_id, position, \
                   description, quantity, unit, unit_price, vat_category, vat_basis_points) \
                   SELECT organization_id, id, 1, 'Fictional work', 1, 'piece', 50.00, 'S', \
                   2100 FROM documents WHERE id = $1";
        sqlx::query(sql).bind(id).execute(&mut *tx).await.unwrap();
        let frozen = documents::freeze(&mut tx, id).await.unwrap();
        let sql = "UPDATE documents SET status = 'imported', number = $2, \
                   issue_date = (now() AT TIME ZONE 'Europe/Amsterdam')::date - $3, \
                   seller = $4, buyer = $5, frozen_totals = $6 WHERE id = $1";
        let query = sqlx::query(sql)
            .bind(id)
            .bind(number)
            .bind(days)
            .bind(Json(seller))
            .bind(Json(buyer))
            .bind(frozen);
        query.execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        id
    }

    pub async fn policy(&self) -> ReminderPolicy {
        get_policy(self.db(), self.org).await.unwrap()
    }

    pub async fn set_policy(&self, change: impl FnOnce(&mut PolicyInput)) -> ReminderPolicy {
        let current = self.policy().await;
        let mut input = input_of(&current);
        change(&mut input);
        let update = UpdatePolicy {
            input,
            recent_auth: true,
        };
        self.run(update).await.unwrap()
    }

    pub async fn sent_days_ago(&self, reminder: Uuid, days: i32) {
        let sql = "UPDATE reminders SET decided_at = now() - make_interval(days => $2) \
                   WHERE id = $1";
        let query = sqlx::query(sql).bind(reminder).bind(days);
        query.execute(self.db().pool()).await.unwrap();
    }

    pub async fn rows(&self, document: Uuid) -> Vec<(i32, String)> {
        let sql = "SELECT level, status FROM reminders WHERE document_id = $1 ORDER BY seq";
        let query = sqlx::query_as(sql).bind(document);
        query.fetch_all(self.db().pool()).await.unwrap()
    }

    pub async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    pub async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

pub fn input_of(policy: &ReminderPolicy) -> PolicyInput {
    PolicyInput {
        expected_version: policy.version,
        enabled: policy.enabled,
        level1_days: policy.level1_days,
        level2_days: policy.level2_days,
        level3_days: policy.level3_days,
        min_gap_days: policy.min_gap_days,
        auto_send: policy.auto_send,
    }
}
