#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{
    AddLine, CreateDocument, Document, DocumentLine, HeaderInput, LineInput, LineTier, LineVat,
    TierInput, TierMode,
};
use invoicing::choice::QuantityChoice;
use invoicing::{AcceptQuote, ConvertQuote, SendQuote};
use kernel::UserId;
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId};
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use sqlx::types::Uuid;

fn s(value: &str) -> Option<String> {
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

fn line(description: &str, quantity: &str, price: &str) -> LineInput {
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

fn flyers() -> LineInput {
    LineInput {
        tiers: Some(vec![tier("500", "0.80"), tier("1000", "0.60")]),
        ..line("Flyers", "250", "1.00")
    }
}

fn posters() -> LineInput {
    LineInput {
        tiers: Some(vec![tier("500", "95.00"), tier("1000", "135.00")]),
        tier_mode: Some(TierMode::Package),
        ..line("Posters", "500", "95.00")
    }
}

fn optional(description: &str, price: &str) -> LineInput {
    LineInput {
        optional: Some(true),
        ..line(description, "1", price)
    }
}

fn pick(line_id: Uuid, quantity: &str) -> QuantityChoice {
    QuantityChoice {
        line_id,
        quantity: quantity.into(),
    }
}

fn convert(quote: &Document, quantities: Vec<QuantityChoice>) -> ConvertQuote {
    ConvertQuote {
        id: quote.id,
        expected_version: quote.version,
        include_optional: None,
        quantities: Some(quantities),
    }
}

fn fields<T: std::fmt::Debug>(result: AppResult<T>) -> Vec<(String, &'static str)> {
    let Err(AppError::Validation { fields }) = result else {
        panic!("expected Err(AppError::Validation), got {result:?}")
    };
    fields
        .into_iter()
        .map(|f| (f.field, f.code.as_str()))
        .collect()
}

fn refusal(code: &'static str) -> Vec<(String, &'static str)> {
    vec![("quantities".to_string(), code)]
}

fn shown(line: &DocumentLine) -> (&str, &str, &str, TierMode) {
    (
        line.quantity.as_str(),
        line.unit_price.as_str(),
        line.net.as_str(),
        line.tier_mode,
    )
}

fn pair(tier: &LineTier) -> (&str, &str) {
    (tier.from_quantity.as_str(), tier.unit_price.as_str())
}

fn tiers(line: &DocumentLine) -> Vec<(&str, &str)> {
    line.tiers.iter().map(pair).collect()
}

type Choices = (Option<Vec<Uuid>>, Option<Vec<QuantityChoice>>);

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
    client: Uuid,
}

impl World {
    async fn new() -> World {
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

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, self.org, R::Owner, cmd).await
    }

    async fn accepted(&self, lines: &[LineInput]) -> Document {
        self.accepted_with(lines, |_| Choices::default()).await
    }

    async fn accepted_with(
        &self,
        lines: &[LineInput],
        choose: impl Fn(&Document) -> Choices,
    ) -> Document {
        let header = HeaderInput {
            client_id: self.client,
            locale: s("nl"),
            discount_basis_points: Some(0),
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
            issue_date: s("2026-03-02"),
            valid_days: None,
        };
        let sent = self.run(send).await.unwrap();
        let (include_optional, quantities) = choose(&sent);
        let accept = AcceptQuote {
            id: sent.id,
            expected_version: sent.version,
            signer_name: "Ann Example".into(),
            signer_email: None,
            include_optional,
            quantities,
            allow_expired: Some(true),
        };
        self.run(accept).await.unwrap()
    }

    async fn converted(&self, quote: Uuid) -> i64 {
        let sql = "SELECT count(*) FROM documents WHERE related_document_id = $1";
        let query = sqlx::query_scalar(sql).bind(quote);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

#[tokio::test]
async fn e1_a_unit_tier_line_takes_the_chosen_tier_quantity() {
    let w = World::new().await;
    let lines = [flyers(), line("Setup", "1", "40.00")];
    let chosen = |sent: &Document| (None, Some(vec![pick(sent.lines[0].id, "1000")]));
    let quote = w.accepted_with(&lines, chosen).await;
    let flyers = quote.lines[0].id;
    let invoice = w.run(convert(&quote, vec![pick(flyers, "1000")])).await;
    let invoice = invoice.unwrap();
    let line = &invoice.lines[0];
    assert_eq!(shown(line), ("1000", "1", "600.00", TierMode::Unit));
    assert_eq!(tiers(line), [("500", "0.8"), ("1000", "0.6")]);
    assert_eq!(line.effective_unit_price, "0.6");
    assert_eq!(invoice.lines.len(), 2);
    assert_eq!(invoice.lines[1].net, "40.00");
    assert_eq!(invoice.totals.lines_net, "640.00");
    assert_eq!(invoice.totals.payable, "774.40");
    w.drop().await;
}

#[tokio::test]
async fn e2_the_quote_quantity_stays_and_other_quantities_are_refused() {
    let w = World::new().await;
    let quote = w.accepted(&[flyers()]).await;
    let flyers = quote.lines[0].id;
    for quantity in ["750", "1", "x"] {
        let refused = w.run(convert(&quote, vec![pick(flyers, quantity)])).await;
        assert_eq!(
            fields(refused),
            refusal("quantity_not_offered"),
            "{quantity}"
        );
    }
    assert_eq!(w.converted(quote.id).await, 0);
    let invoice = w.run(convert(&quote, vec![pick(flyers, "250.00")])).await;
    let invoice = invoice.unwrap();
    assert_eq!(
        shown(&invoice.lines[0]),
        ("250", "1", "250.00", TierMode::Unit)
    );
    assert_eq!(invoice.totals.lines_net, "250.00");
    assert_eq!(w.converted(quote.id).await, 1);
    w.drop().await;
}

#[tokio::test]
async fn e3_a_package_line_takes_the_chosen_package() {
    let w = World::new().await;
    let chosen = |sent: &Document| (None, Some(vec![pick(sent.lines[0].id, "1000")]));
    let quote = w.accepted_with(&[posters()], chosen).await;
    let posters = quote.lines[0].id;
    for quantity in ["750", "250", "x"] {
        let refused = w.run(convert(&quote, vec![pick(posters, quantity)])).await;
        let expected = refusal("package_quantity_not_a_tier");
        assert_eq!(fields(refused), expected, "{quantity}");
    }
    assert_eq!(w.converted(quote.id).await, 0);
    let invoice = w.run(convert(&quote, vec![pick(posters, "1000")])).await;
    let line = &invoice.unwrap().lines[0];
    assert_eq!(shown(line), ("1000", "135", "135.00", TierMode::Package));
    assert_eq!(tiers(line), [("500", "95"), ("1000", "135")]);
    w.drop().await;
}

#[tokio::test]
async fn e4_lines_without_tiers_or_of_another_document_are_unknown() {
    let w = World::new().await;
    let quote = w.accepted(&[flyers(), line("Setup", "1", "40.00")]).await;
    let other = w.accepted(&[posters()]).await;
    let ids = [quote.lines[1].id, other.lines[0].id, Uuid::new_v4()];
    for line_id in ids {
        let choices = vec![pick(quote.lines[0].id, "500"), pick(line_id, "500")];
        let refused = w.run(convert(&quote, choices)).await;
        assert_eq!(fields(refused), refusal("unknown_line"));
    }
    assert_eq!(w.converted(quote.id).await, 0);
    w.drop().await;
}

#[tokio::test]
async fn e5_package_unit_tier_and_optional_choices_apply_together() {
    let w = World::new().await;
    let lines = [
        posters(),
        flyers(),
        optional("Design", "50.00"),
        optional("Rush", "25.00"),
    ];
    let chosen = |sent: &Document| {
        let ids: Vec<Uuid> = sent.lines.iter().map(|line| line.id).collect();
        let choices = vec![pick(ids[1], "500"), pick(ids[0], "1000")];
        (Some(vec![ids[2]]), Some(choices))
    };
    let quote = w.accepted_with(&lines, chosen).await;
    let ids: Vec<Uuid> = quote.lines.iter().map(|line| line.id).collect();
    let choices = vec![pick(ids[1], "500"), pick(ids[0], "1000")];
    let command = ConvertQuote {
        include_optional: Some(vec![ids[2]]),
        ..convert(&quote, choices)
    };
    let invoice = w.run(command).await.unwrap();
    let names = invoice.lines.iter().map(|l| l.description.as_str());
    assert_eq!(names.collect::<Vec<_>>(), ["Posters", "Flyers", "Design"]);
    let package = ("1000", "135", "135.00", TierMode::Package);
    assert_eq!(shown(&invoice.lines[0]), package);
    let unit = ("500", "1", "400.00", TierMode::Unit);
    assert_eq!(shown(&invoice.lines[1]), unit);
    assert_eq!(invoice.lines[2].net, "50.00");
    assert!(invoice.lines.iter().all(|line| !line.optional));
    assert_eq!(invoice.totals.lines_net, "585.00");
    w.drop().await;
}
