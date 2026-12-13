#![cfg(test)]

use commands::batch::PERMISSION_DENIED;
use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{
    AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat, PeriodInput, TierInput,
    TierMode,
};
use invoicing::convert::PackageChoice;
use invoicing::{AcceptQuote, ConvertQuote, IssueInvoice, SendQuote};
use kernel::UserId;
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, Permission, TenantId};
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use serde_json::{Value, json};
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
        iban: Some(iban("ZZZZ0000000001")),
        ..ProfileInput::default()
    }
}

fn iban(bban: &str) -> String {
    let digit = |c: char| match c {
        '0'..='9' => c.to_string(),
        _ => (u32::from(c) - u32::from('A') + 10).to_string(),
    };
    let digits: String = format!("{bban}NL00").chars().map(digit).collect();
    let rest = digits
        .bytes()
        .fold(0, |rest, digit| (rest * 10 + u64::from(digit - b'0')) % 97);
    format!("NL{:02}{bban}", 98 - rest)
}

fn line(description: &str, price: &str, optional: bool) -> LineInput {
    LineInput {
        optional: Some(optional),
        ..LineInput::item(
            description,
            "1",
            "piece",
            price,
            LineVat {
                category: "S".into(),
                basis_points: 2100,
            },
        )
    }
}

fn three_lines() -> [LineInput; 3] {
    let mut a = line("A", "100.00", false);
    a.tiers = Some(vec![TierInput {
        from_quantity: "10".into(),
        unit_price: "90.00".into(),
    }]);
    [a, line("B", "30.00", true), line("C", "20.00", true)]
}

fn convert(quote: &Document, include: Option<Vec<Uuid>>) -> ConvertQuote {
    ConvertQuote {
        id: quote.id,
        expected_version: quote.version,
        include_optional: include,
        packages: None,
    }
}

fn code<T: std::fmt::Debug>(result: AppResult<T>) -> &'static str {
    result.unwrap_err().code().as_str()
}

fn fields<T: std::fmt::Debug>(result: AppResult<T>) -> Vec<(String, &'static str)> {
    let Err(AppError::Validation { fields }) = result else {
        unreachable!("{result:?}")
    };
    fields
        .into_iter()
        .map(|f| (f.field, f.code.as_str()))
        .collect()
}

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
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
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

    async fn run_as<C: Command>(&self, role: R, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, self.org, role, cmd).await
    }

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        self.run_as(R::Owner, cmd).await
    }

    async fn draft(&self, kind: &str, lines: &[LineInput]) -> Document {
        let header = HeaderInput {
            client_id: self.client,
            locale: s("nl"),
            discount_basis_points: Some(0),
            notes: s("Quote notes"),
            buyer_reference: None,
        };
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

    async fn sent(&self, lines: &[LineInput]) -> Document {
        let draft = self.draft("quote", lines).await;
        let send = SendQuote {
            id: draft.id,
            expected_version: draft.version,
            issue_date: s("2026-03-02"),
            valid_days: None,
        };
        self.run(send).await.unwrap()
    }

    async fn accepted(&self, lines: &[LineInput]) -> Document {
        let sent = self.sent(lines).await;
        let accept = AcceptQuote {
            id: sent.id,
            expected_version: sent.version,
        };
        self.run(accept).await.unwrap()
    }

    async fn get(&self, id: Uuid) -> Document {
        documents::get_document(self.db(), self.org, id)
            .await
            .unwrap()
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
async fn e5_an_accepted_quote_becomes_a_draft_invoice() {
    let w = World::new().await;
    let quote = w.accepted(&three_lines()).await;
    assert_eq!(quote.number.as_deref(), Some("O-2026-0001"));
    assert_eq!(quote.converted_to, None);
    let c = quote.lines[2].id;
    let invoice = w.run(convert(&quote, Some(vec![c]))).await.unwrap();
    assert_eq!(
        (invoice.kind.as_str(), invoice.status.as_str()),
        ("invoice", "draft")
    );
    let lines: Vec<_> = invoice
        .lines
        .iter()
        .map(|l| {
            (
                l.position,
                l.description.as_str(),
                l.optional,
                l.quantity.as_str(),
            )
        })
        .collect();
    assert_eq!(lines, [(1, "A", false, "1"), (2, "C", false, "1")]);
    assert_eq!(invoice.lines[0].tiers, quote.lines[0].tiers);
    assert_eq!(invoice.lines[0].tiers.len(), 1);
    let related = serde_json::to_value(&invoice.related).unwrap();
    let expected = json!({ "id": quote.id, "kind": "quote", "number": "O-2026-0001", "issue_date": "2026-03-02",
                           "relation": "converted_from" });
    assert_eq!(related, expected);
    assert_eq!(invoice.totals.payable, "145.20");
    assert_eq!(invoice.optional_lines_net, "0.00");
    assert_eq!(invoice.client_id, quote.client_id);
    assert_eq!(invoice.locale, quote.locale);
    assert_eq!(invoice.discount_basis_points, Some(0));
    assert_eq!(invoice.notes.as_deref(), Some("Quote notes"));
    assert_eq!(invoice.credited_total.as_deref(), Some("0.00"));
    assert_eq!(invoice.open_total.as_deref(), Some("145.20"));
    let shown = w.get(quote.id).await;
    let converted = serde_json::to_value(&shown.converted_to).unwrap();
    assert_eq!(converted, json!({ "id": invoice.id, "number": null }));
    assert_eq!(
        (shown.version, shown.status.as_str()),
        (quote.version, "accepted")
    );
    let again = w.run(convert(&quote, None)).await;
    assert_eq!(again.unwrap_err().code(), "already_converted");
    let issue = IssueInvoice {
        id: invoice.id,
        expected_version: invoice.version,
        issue_date: s("2026-03-02"),
    };
    w.run(issue).await.unwrap();
    let shown = w.get(quote.id).await.converted_to.unwrap();
    assert_eq!(shown.number.as_deref(), Some("F-2026-0001"));
    let sql = "SELECT input::text FROM audit_log WHERE command = $1 AND outcome = 'ok'";
    let query = sqlx::query_scalar(sql).bind("documents.convert_quote");
    let audit: Vec<String> = query.fetch_all(w.db().pool()).await.unwrap();
    let audit: Value = serde_json::from_str(&audit[0]).unwrap();
    assert_eq!(audit["output"], serde_json::to_value(&invoice).unwrap());
    w.drop().await;
}

#[tokio::test]
async fn e5_without_a_choice_optional_lines_are_dropped() {
    let w = World::new().await;
    let lines = [line("B", "30.00", true), line("A", "100.00", false)];
    let quote = w.accepted(&lines).await;
    let invoice = w.run(convert(&quote, None)).await.unwrap();
    let kept: Vec<_> = invoice
        .lines
        .iter()
        .map(|l| (l.position, l.description.as_str()))
        .collect();
    assert_eq!(kept, [(1, "A")]);
    assert_eq!(invoice.totals.payable, "121.00");
    let other = w.accepted(&lines).await;
    let all = Some(vec![other.lines[0].id, other.lines[0].id]);
    let invoice = w.run(convert(&other, all)).await.unwrap();
    let kept: Vec<_> = invoice
        .lines
        .iter()
        .map(|l| (l.position, l.description.as_str()))
        .collect();
    assert_eq!(kept, [(1, "B"), (2, "A")]);
    let empty = w
        .run(convert(&w.accepted(&lines).await, Some(Vec::new())))
        .await;
    assert_eq!(empty.unwrap().lines.len(), 1);
    w.drop().await;
}

#[tokio::test]
async fn e6_only_accepted_quotes_and_their_optional_lines_convert() {
    let w = World::new().await;
    let sent = w.sent(&three_lines()).await;
    assert_eq!(
        code(w.run(convert(&sent, None)).await),
        "invalid_transition"
    );
    let invoice = w.draft("invoice", &[line("A", "1.00", false)]).await;
    assert_eq!(
        code(w.run(convert(&invoice, None)).await),
        "invalid_transition"
    );
    let quote = w.accepted(&three_lines()).await;
    let stale = ConvertQuote {
        expected_version: quote.version - 1,
        ..convert(&quote, None)
    };
    assert_eq!(code(w.run(stale).await), "stale_version");
    let ghost = ConvertQuote {
        id: Uuid::new_v4(),
        ..convert(&quote, None)
    };
    assert_eq!(w.run(ghost).await.unwrap_err(), AppError::NotFound);
    let unknown = [("include_optional".to_string(), "unknown_line")];
    let required = convert(&quote, Some(vec![quote.lines[0].id]));
    assert_eq!(fields(w.run(required).await), unknown);
    let foreign = convert(&quote, Some(vec![sent.lines[1].id]));
    assert_eq!(fields(w.run(foreign).await), unknown);
    let denied = AppError::Denied {
        code: PERMISSION_DENIED,
    };
    let read_only = w.run_as(R::ReadOnly, convert(&quote, None)).await;
    assert_eq!(read_only.unwrap_err(), denied);
    assert_eq!(w.converted(quote.id).await, 0);
    assert_eq!(ConvertQuote::NAME, "documents.convert_quote");
    assert_eq!(ConvertQuote::PERMISSION, Permission::DocumentsWrite);
    let member = w.run_as(R::Member, convert(&quote, None)).await;
    assert_eq!(member.unwrap().kind, "invoice");
    w.drop().await;
}

#[tokio::test]
async fn e7_concurrent_conversions_convert_once() {
    let w = World::new().await;
    let quote = w.accepted(&three_lines()).await;
    let actor = Actor {
        user_id: w.user,
        kind: ActorKind::Human,
    };
    let spawn = || {
        let (db, org, cmd) = (w.db().clone(), w.org, convert(&quote, None));
        tokio::spawn(async move { execute(&db, actor, org, R::Owner, cmd).await })
    };
    let tasks = [spawn(), spawn()];
    let mut outcomes = Vec::new();
    for task in tasks {
        outcomes.push(task.await.unwrap().map(|document| document.kind));
    }
    outcomes.sort_by_key(|outcome| outcome.is_err());
    assert_eq!(outcomes[0], Ok("invoice".into()));
    assert_eq!(outcomes[1].clone().unwrap_err().code(), "already_converted");
    assert_eq!(w.converted(quote.id).await, 1);
    w.drop().await;
}

fn flyers() -> LineInput {
    let tier = |from: &str, price: &str| TierInput {
        from_quantity: from.into(),
        unit_price: price.into(),
    };
    LineInput {
        tiers: Some(vec![
            tier("500", "95.00"),
            tier("1000", "135.00"),
            tier("2500", "195.00"),
        ]),
        tier_mode: Some(TierMode::Package),
        details: Some("Full colour, both sides".into()),
        period: Some(PeriodInput {
            start: Some("2026-03-01".into()),
            end: Some("2026-03-31".into()),
            label: Some("Periode".into()),
        }),
        ..LineInput {
            unit: "sheet".into(),
            quantity: "1000".into(),
            ..line("Flyers", "135.00", false)
        }
    }
}

fn choose(quote: &Document, line_id: Uuid, quantity: &str) -> ConvertQuote {
    let choice = PackageChoice {
        line_id,
        quantity: quantity.into(),
    };
    ConvertQuote {
        packages: Some(vec![choice]),
        ..convert(quote, None)
    }
}

#[tokio::test]
async fn e6_a_converted_quote_takes_the_chosen_package() {
    let w = World::new().await;
    let quote = w.accepted(&[flyers(), line("Setup", "40.00", false)]).await;
    let (package, plain) = (quote.lines[0].id, quote.lines[1].id);
    let not_a_tier = [("packages".to_string(), "package_quantity_not_a_tier")];
    for quantity in ["1200", "x", "-2500"] {
        let refused = w.run(choose(&quote, package, quantity)).await;
        assert_eq!(fields(refused), not_a_tier, "{quantity}");
    }
    let unknown = [("packages".to_string(), "unknown_line")];
    for line_id in [plain, Uuid::new_v4()] {
        assert_eq!(fields(w.run(choose(&quote, line_id, "500")).await), unknown);
    }
    assert_eq!(w.converted(quote.id).await, 0);
    let mut twice = choose(&quote, package, "500");
    if let Some(choices) = twice.packages.as_mut() {
        choices.push(PackageChoice {
            line_id: package,
            quantity: "2500".into(),
        });
    }
    let invoice = w.run(twice).await.unwrap();
    let line = &invoice.lines[0];
    assert_eq!(
        (line.quantity.as_str(), line.net.as_str()),
        ("2500", "195.00")
    );
    assert_eq!(line.unit_price, "195");
    assert_eq!(line.tier_mode, TierMode::Package);
    assert_eq!(line.details.as_deref(), Some("Full colour, both sides"));
    assert_eq!(line.tiers.len(), 3);
    let period = line.period.as_ref().unwrap();
    assert_eq!(period.end.as_deref(), Some("2026-03-31"));
    assert_eq!(period.label.as_deref(), Some("Periode"));
    assert_eq!(invoice.lines.len(), 2);
    assert_eq!(invoice.lines[1].net, "40.00");
    assert_eq!(invoice.totals.lines_net, "235.00");
    w.drop().await;
    let w = World::new().await;
    let quote = w.accepted(&[flyers()]).await;
    let invoice = w.run(convert(&quote, None)).await.unwrap();
    let line = &invoice.lines[0];
    assert_eq!(
        (line.quantity.as_str(), line.net.as_str()),
        ("1000", "135.00")
    );
    assert_eq!(line.unit_price, "135");
    assert_eq!(line.effective_unit_price, "0.135");
    w.drop().await;
}
