use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat, RemoveLine};
use invoicing::{CreditInvoice, IssueInvoice};
use kernel::UserId;
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId};
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use serde_json::Value;
use sqlx::types::Uuid;

pub fn numeric(text: &str) -> String {
    let digit = |c: char| match c {
        '0'..='9' => c.to_string(),
        _ => (u32::from(c) - u32::from('A') + 10).to_string(),
    };
    text.chars().map(digit).collect()
}

pub fn iban(bban: &str) -> String {
    let digits = numeric(&format!("{bban}NL00"));
    let rest = digits
        .bytes()
        .fold(0, |rest, digit| (rest * 10 + u64::from(digit - b'0')) % 97);
    format!("NL{:02}{bban}", 98 - rest)
}

pub fn s(value: &str) -> Option<String> {
    Some(value.to_string())
}

pub fn complete() -> ProfileInput {
    ProfileInput {
        legal_name: s("Seller Test BV"),
        address: ProfileAddressInput {
            street: s("Teststraat 1"),
            postal_code: s("1234 AB"),
            city: s("Teststad"),
            country_code: s("NL"),
        },
        vat_number: s("NL123456789B01"),
        coc_number: s("12345678"),
        iban: Some(iban("ZZZZ0000000001")),
        ..ProfileInput::default()
    }
}

pub fn line(description: &str, price: &str, basis_points: u32) -> LineInput {
    LineInput {
        description: description.into(),
        quantity: "1".into(),
        unit: "piece".into(),
        unit_price: price.into(),
        vat: LineVat {
            category: "S".into(),
            basis_points,
        },
        kind: None,
        optional: None,
        tiers: None,
    }
}

pub fn two_lines() -> [LineInput; 2] {
    [line("Design", "100.00", 2100), line("Print", "50.00", 900)]
}

pub fn issue(document: &Document, date: &str) -> IssueInvoice {
    IssueInvoice {
        id: document.id,
        expected_version: document.version,
        issue_date: Some(date.into()),
    }
}

pub fn credit(document: &Document) -> CreditInvoice {
    CreditInvoice {
        id: document.id,
        expected_version: document.version,
    }
}

pub fn code<T: std::fmt::Debug>(result: AppResult<T>) -> &'static str {
    result.unwrap_err().code().as_str()
}

pub fn fields<T: std::fmt::Debug>(result: AppResult<T>) -> Vec<(String, &'static str)> {
    let Err(AppError::Validation { fields }) = result else {
        unreachable!("{result:?}")
    };
    fields
        .into_iter()
        .map(|f| (f.field, f.code.as_str()))
        .collect()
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
        let sql = "INSERT INTO organizations (name, slug) VALUES ('alpha', 'alpha') RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name, payment_term_days) \
                   VALUES ($1, 'company', 'Buyer Test BV', 14) RETURNING id";
        let client = sqlx::query_scalar(sql).bind(org).fetch_one(pool).await;
        let world = World {
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
            client: client.unwrap(),
            test_db,
        };
        world.profile(complete()).await;
        world
    }

    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub async fn run_as<C: Command>(&self, role: R, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, self.org, role, cmd).await
    }

    pub async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        self.run_as(R::Owner, cmd).await
    }

    pub async fn profile(&self, profile: ProfileInput) {
        let version = get_profile(self.db(), self.org).await.unwrap().version;
        let update = UpdateProfile {
            expected_version: version,
            profile,
        };
        self.run(update).await.unwrap();
    }

    pub async fn draft(&self, kind: &str, header: HeaderInput, lines: &[LineInput]) -> Document {
        let create = CreateDocument {
            kind: kind.into(),
            header,
        };
        let mut document = self.run(create).await.unwrap();
        for line in lines {
            let add = AddLine {
                id: document.id,
                expected_version: document.version,
                line: line.clone(),
                position: None,
            };
            document = self.run(add).await.unwrap();
        }
        document
    }

    pub fn header(&self) -> HeaderInput {
        HeaderInput {
            client_id: self.client,
            locale: None,
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
        }
    }

    pub async fn issued(&self, lines: &[LineInput]) -> Document {
        let draft = self.draft("invoice", self.header(), lines).await;
        self.run(issue(&draft, "2026-03-02")).await.unwrap()
    }

    pub async fn get(&self, id: Uuid) -> Document {
        documents::get_document(self.db(), self.org, id)
            .await
            .unwrap()
    }

    pub async fn remove(&self, document: &Document, index: usize) -> Document {
        let remove = RemoveLine {
            id: document.id,
            expected_version: document.version,
            line_id: document.lines[index].id,
        };
        self.run(remove).await.unwrap()
    }

    pub async fn audit(&self, command: &str) -> Vec<Value> {
        let sql = "SELECT input::text FROM audit_log WHERE command = $1 AND outcome = 'ok'";
        let query = sqlx::query_scalar(sql).bind(command);
        let rows: Vec<String> = query.fetch_all(self.db().pool()).await.unwrap();
        rows.iter()
            .map(|r| serde_json::from_str(r).unwrap())
            .collect()
    }

    pub async fn counter(&self, kind: &str) -> Option<i32> {
        let sql = "SELECT last_value FROM number_counters WHERE kind = $1";
        let query = sqlx::query_scalar(sql).bind(kind);
        query.fetch_optional(self.db().pool()).await.unwrap()
    }

    pub async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}
