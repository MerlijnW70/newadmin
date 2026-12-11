use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat};
use invoicing::{IssueInvoice, SendQuote};
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, TenantId, UserId};
use mail::SendDocumentMail;
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use uuid::Uuid;

pub fn s(value: &str) -> Option<String> {
    Some(value.to_string())
}

pub struct World {
    pub test_db: TestDb,
    pub org: TenantId,
    pub user: UserId,
    pub client: Uuid,
}

impl World {
    pub async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Alpha', 'alpha') RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) \
                   VALUES ('owner@example.com', 'Owner') RETURNING id";
        let user: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name, coc_number, email) \
                   VALUES ($1, 'company', 'Fictional Buyer BV', '87654321', \
                   'buyer@example.com') RETURNING id";
        let client = sqlx::query_scalar(sql)
            .bind(org)
            .fetch_one(pool)
            .await
            .unwrap();
        let world = World {
            test_db,
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
            client,
        };
        let version = get_profile(world.db(), world.org).await.unwrap().version;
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
        world.run(update).await.unwrap();
        world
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
        let actor = self.actor(ActorKind::Human);
        execute(self.db(), actor, self.org, R::Owner, cmd).await
    }

    pub async fn draft(&self, kind: &str, locale: Option<&str>) -> Document {
        let header = HeaderInput {
            client_id: self.client,
            locale: locale.map(String::from),
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
        };
        let create = CreateDocument {
            kind: kind.into(),
            header,
        };
        let document = self.run(create).await.unwrap();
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
        self.run(add).await.unwrap()
    }

    pub async fn issue(&self, document: &Document) -> Document {
        let issue = IssueInvoice {
            id: document.id,
            expected_version: document.version,
            issue_date: s("2026-03-02"),
        };
        self.run(issue).await.unwrap()
    }

    pub async fn invoice(&self, locale: Option<&str>) -> Document {
        let draft = self.draft("invoice", locale).await;
        self.issue(&draft).await
    }

    pub async fn quote(&self) -> Document {
        let draft = self.draft("quote", None).await;
        let send = SendQuote {
            id: draft.id,
            expected_version: draft.version,
            issue_date: s("2026-03-02"),
            valid_days: Some(30),
        };
        self.run(send).await.unwrap()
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

pub fn request(document: Uuid) -> SendDocumentMail {
    SendDocumentMail {
        document_id: document,
        to: vec!["buyer@example.com".into()],
        cc: Vec::new(),
        subject: "Factuur F-2026-0001".into(),
        body: "Beste klant,\n\nZie de bijlage.".into(),
        attach_pdf: true,
        attach_ubl: true,
    }
}
