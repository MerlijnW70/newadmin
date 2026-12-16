use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{
    AddLine, CreateDocument, Document, DocumentStatus, HeaderInput, LineInput, LineVat, TierInput,
    TierMode,
};
use invoicing::choice::QuantityChoice;
use invoicing::{AcceptQuote, ConvertQuote, SendQuote};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use sqlx::types::Uuid;

pub fn s(value: &str) -> Option<String> {
    Some(value.to_string())
}

fn profile() -> ProfileInput {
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
        iban: s("BE68539007547034"),
        ..ProfileInput::default()
    }
}

pub fn line(description: &str, quantity: &str, price: &str) -> LineInput {
    LineInput::item(
        description,
        quantity,
        "piece",
        price,
        LineVat {
            category: "S".into(),
            basis_points: 2100,
        },
    )
}

fn tier(from: &str, price: &str) -> TierInput {
    TierInput {
        from_quantity: from.into(),
        unit_price: price.into(),
    }
}

pub fn flyers() -> LineInput {
    LineInput {
        tiers: Some(vec![tier("500", "0.80"), tier("1000", "0.60")]),
        ..line("Flyers", "250", "1.00")
    }
}

pub fn posters() -> LineInput {
    LineInput {
        tiers: Some(vec![tier("500", "95.00"), tier("1000", "135.00")]),
        tier_mode: Some(TierMode::Package),
        ..line("Posters", "500", "95.00")
    }
}

pub fn optional(description: &str, price: &str) -> LineInput {
    LineInput {
        optional: Some(true),
        ..line(description, "1", price)
    }
}

pub fn pick(line_id: Uuid, quantity: &str) -> QuantityChoice {
    QuantityChoice {
        line_id,
        quantity: quantity.into(),
    }
}

pub fn accept(quote: &Document) -> AcceptQuote {
    AcceptQuote {
        id: quote.id,
        expected_version: quote.version,
        signer_name: "Ann Example".into(),
        signer_email: None,
        include_optional: None,
        quantities: None,
        allow_expired: Some(true),
    }
}

pub fn convert(quote: &Document) -> ConvertQuote {
    ConvertQuote {
        id: quote.id,
        expected_version: quote.version,
        include_optional: None,
        quantities: None,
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

pub fn refusal(field: &str, code: &'static str) -> Vec<(String, &'static str)> {
    vec![(field.to_string(), code)]
}

pub fn code<T: std::fmt::Debug>(result: AppResult<T>) -> &'static str {
    result.unwrap_err().code().as_str()
}

pub struct World {
    test_db: TestDb,
    pub org: TenantId,
    pub user: UserId,
    client: Uuid,
}

impl World {
    pub async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('alpha', 'alpha') RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) \
                   VALUES ('owner@example.com', 'Owner') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name, document_locale) \
                   VALUES ($1, 'company', 'Buyer Test BV', 'en') RETURNING id";
        let client = sqlx::query_scalar(sql).bind(org).fetch_one(pool).await;
        let world = World {
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
            client: client.unwrap(),
            test_db,
        };
        let version = get_profile(world.db(), world.org).await.unwrap().version;
        let update = UpdateProfile {
            expected_version: version,
            profile: profile(),
        };
        world.run(update).await.unwrap();
        world
    }

    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, self.org, R::Owner, cmd).await
    }

    pub async fn sent_on(&self, lines: &[LineInput], date: Option<&str>, days: u16) -> Document {
        let header = HeaderInput {
            client_id: self.client,
            locale: s("nl"),
            discount_basis_points: Some(1000),
            notes: None,
            buyer_reference: None,
            subject: None,
            intro: None,
        };
        let create = CreateDocument {
            kind: "quote".into(),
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
        let send = SendQuote {
            id: document.id,
            expected_version: document.version,
            issue_date: date.map(String::from),
            valid_days: Some(days),
        };
        self.run(send).await.unwrap()
    }

    pub async fn sent(&self, lines: &[LineInput]) -> Document {
        self.sent_on(lines, s("2026-03-02").as_deref(), 30).await
    }

    pub async fn rows(&self, quote: Uuid) -> i64 {
        let sql = "SELECT count(*) FROM quote_acceptances WHERE document_id = $1";
        let query = sqlx::query_scalar(sql).bind(quote);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    pub async fn status(&self, quote: Uuid) -> DocumentStatus {
        let sql = "SELECT status FROM documents WHERE id = $1";
        let query = sqlx::query_scalar::<_, String>(sql).bind(quote);
        let status = query.fetch_one(self.db().pool()).await.unwrap();
        DocumentStatus::stored(&status).unwrap()
    }

    pub async fn converted(&self, quote: Uuid) -> i64 {
        let sql = "SELECT count(*) FROM documents WHERE related_document_id = $1";
        let query = sqlx::query_scalar(sql).bind(quote);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    pub async fn sql(&self, sql: &str, quote: Uuid) -> Result<u64, String> {
        let query = sqlx::query(sql).bind(quote);
        let done = query.execute(self.db().pool()).await;
        done.map(|done| done.rows_affected())
            .map_err(|error| error.to_string())
    }

    pub async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}
