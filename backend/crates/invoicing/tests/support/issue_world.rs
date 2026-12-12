use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat};
use invoicing::IssueInvoice;
use kernel::UserId;
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, TenantId};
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

pub fn mod97(digits: &str) -> u64 {
    let mut rest = String::new();
    for chunk in digits.as_bytes().chunks(7) {
        rest.push_str(std::str::from_utf8(chunk).unwrap());
        rest = (rest.parse::<u64>().unwrap() % 97).to_string();
    }
    rest.parse().unwrap()
}

pub fn iban(country: &str, bban: &str) -> String {
    let check = 98 - mod97(&numeric(&format!("{bban}{country}00")));
    format!("{country}{check:02}{bban}")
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
        iban: Some(iban("NL", "ZZZZ0000000001")),
        bic: s("ZZZZNL2A"),
        email: s("billing@example.test"),
        phone: s("+31 20 123"),
        website: s("https://example.test"),
    }
}

pub fn line(price: &str, kind: Option<&str>) -> LineInput {
    LineInput {
        description: "Work".into(),
        quantity: "1".into(),
        unit: "piece".into(),
        unit_price: price.into(),
        vat: LineVat {
            category: "S".into(),
            basis_points: 2100,
        },
        kind: kind.map(String::from),
        optional: None,
        tiers: None,
    }
}

pub fn header(client_id: Uuid) -> HeaderInput {
    HeaderInput {
        client_id,
        locale: None,
        discount_basis_points: None,
        notes: None,
        buyer_reference: None,
    }
}

pub fn issue(document: &Document, date: Option<&str>) -> IssueInvoice {
    IssueInvoice {
        id: document.id,
        expected_version: document.version,
        issue_date: date.map(String::from),
    }
}

pub fn code<T: std::fmt::Debug>(result: AppResult<T>) -> &'static str {
    result.unwrap_err().code().as_str()
}

pub struct World {
    pub test_db: TestDb,
    pub org: TenantId,
    pub user: UserId,
}

impl World {
    pub async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('alpha', 'alpha') RETURNING id";
        let org = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let world = World {
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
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

    pub async fn archive(&self, client: Uuid, archived: bool) {
        let sql = "UPDATE clients SET archived_at = CASE WHEN $2 THEN now() END WHERE id = $1";
        let query = sqlx::query(sql).bind(client).bind(archived);
        query.execute(self.db().pool()).await.unwrap();
    }

    pub async fn client(&self, name: &str) -> Uuid {
        let sql = "INSERT INTO clients (organization_id, kind, name, street, postal_code, city, \
                   vat_number, coc_number, email, payment_term_days) VALUES \
                   ($1, 'company', $2, 'Klantweg 2', '5678 CD', 'Klantdorp', 'NL000000000B01', \
                   '87654321', 'buyer@example.test', 14) RETURNING id";
        let query = sqlx::query_scalar(sql).bind(self.org.as_uuid()).bind(name);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    pub async fn draft(&self, kind: &str, client: Uuid, lines: &[LineInput]) -> Document {
        let create = CreateDocument {
            kind: kind.into(),
            header: header(client),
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

    pub async fn invoice(&self, client: Uuid) -> Document {
        self.draft("invoice", client, &[line("100.00", None)]).await
    }

    pub async fn audit(&self, command: &str) -> Vec<(String, Value)> {
        let sql = "SELECT outcome, input::text FROM audit_log WHERE command = $1 ORDER BY id";
        let query = sqlx::query_as(sql).bind(command);
        let rows: Vec<(String, String)> = query.fetch_all(self.db().pool()).await.unwrap();
        let parse = |(outcome, input): (String, String)| (outcome, serde_json::from_str(&input));
        let rows = rows.into_iter().map(parse);
        rows.map(|(outcome, input)| (outcome, input.unwrap()))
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
