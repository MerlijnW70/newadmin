#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{
    AddLine, CreateDocument, Document, DocumentLine, HeaderInput, LineInput, LinePeriod, LineTier,
    LineVat, PeriodInput, TierInput, TierMode, Unit, UpdateLine, validate_line_for,
};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use serde_json::{Value, json};
use sqlx::types::Uuid;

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
                   VALUES ('user@example.com', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name) \
                   VALUES ($1, 'company', 'Acme') RETURNING id";
        let client = sqlx::query_scalar(sql).bind(org).fetch_one(pool).await;
        World {
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
            client: client.unwrap(),
            test_db,
        }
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

    async fn document(&self, kind: &str) -> Document {
        let header = HeaderInput {
            client_id: self.client,
            locale: None,
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
            subject: None,
            intro: None,
        };
        let kind = kind.into();
        self.run(CreateDocument { kind, header }).await.unwrap()
    }

    async fn add(&self, document: &Document, line: LineInput) -> AppResult<Document> {
        let add = AddLine {
            id: document.id,
            expected_version: document.version,
            line,
            position: None,
        };
        self.run(add).await
    }

    async fn sql(&self, sql: &str, id: Uuid) -> Result<(), String> {
        let mut tx = self.db().tenant_tx(self.org).await.unwrap();
        let result = sqlx::query(sql).bind(id).execute(tx.conn()).await;
        result.map_err(|error| error.to_string())?;
        tx.commit().await.map_err(|error| error.to_string())
    }

    async fn issue(&self, id: Uuid) -> Value {
        let mut tx = self.db().tenant_tx(self.org).await.unwrap();
        let frozen = documents::freeze(tx.conn(), id).await.unwrap();
        let sql = "UPDATE documents SET status = 'issued', number = 'N-1', \
                   issue_date = DATE '2026-03-01', seller = '{}'::jsonb, buyer = '{}'::jsonb, \
                   frozen_totals = $2 WHERE id = $1";
        let query = sqlx::query(sql).bind(id).bind(&frozen);
        query.execute(tx.conn()).await.unwrap();
        tx.commit().await.unwrap();
        frozen
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn vat() -> LineVat {
    LineVat {
        category: "S".into(),
        basis_points: 2100,
    }
}

fn tiers(pairs: &[(&str, &str)]) -> Option<Vec<TierInput>> {
    let tier = |(from, price): &(&str, &str)| TierInput {
        from_quantity: from.to_string(),
        unit_price: price.to_string(),
    };
    Some(pairs.iter().map(tier).collect())
}

fn package(quantity: &str) -> LineInput {
    LineInput {
        tiers: tiers(&[("500", "95.00"), ("1000", "135.00"), ("2500", "195.00")]),
        tier_mode: Some(TierMode::Package),
        ..LineInput::item("Flyers", quantity, "sheet", "1.00", vat())
    }
}

fn period(start: Option<&str>, end: Option<&str>, label: Option<&str>) -> Option<PeriodInput> {
    Some(PeriodInput {
        start: start.map(String::from),
        end: end.map(String::from),
        label: label.map(String::from),
    })
}

fn fields(result: AppResult<impl std::fmt::Debug>) -> Vec<(String, String)> {
    let Err(AppError::Validation { fields }) = result else {
        panic!("expected Err(AppError::Validation), got {result:?}")
    };
    let pairs = fields.into_iter();
    pairs
        .map(|f| (f.field, f.code.as_str().to_string()))
        .collect()
}

fn refused(field: &str, code: &str) -> Vec<(String, String)> {
    vec![(field.to_string(), code.to_string())]
}

fn tier(from: &str, price: &str) -> LineTier {
    LineTier {
        from_quantity: from.into(),
        unit_price: price.into(),
    }
}

#[tokio::test]
async fn e1_a_package_line_costs_its_package_price() {
    let w = World::new().await;
    let quote = w.document("quote").await;
    let document = w.add(&quote, package("1000")).await.unwrap();
    let line: &DocumentLine = &document.lines[0];
    assert_eq!(line.tier_mode, TierMode::Package);
    assert_eq!(line.unit, Unit::Sheet);
    assert_eq!(line.quantity, "1000");
    assert_eq!(line.unit_price, "135");
    assert_eq!(line.net, "135.00");
    assert_eq!(line.effective_unit_price, "0.135");
    assert_eq!(line.next_tier, Some(tier("2500", "195")));
    assert_eq!(document.totals.lines_net, "135.00");
    assert_eq!(document.totals.vat_total, "28.35");
    assert_eq!(document.totals.payable, "163.35");
    let largest = w.add(&document, package("2500")).await.unwrap();
    assert_eq!(largest.lines[1].net, "195.00");
    assert_eq!(largest.lines[1].effective_unit_price, "0.078");
    assert_eq!(largest.lines[1].next_tier, None);
    assert_eq!(largest.totals.lines_net, "330.00");
    let stored: (String, String) =
        sqlx::query_as("SELECT tier_mode, unit_price::text FROM document_lines WHERE id = $1")
            .bind(line.id)
            .fetch_one(w.db().pool())
            .await
            .unwrap();
    assert_eq!(stored, ("package".to_string(), "135.0000".to_string()));
    w.drop().await;
}

#[tokio::test]
async fn e2_a_package_quantity_must_be_one_of_the_packages() {
    let w = World::new().await;
    let quote = w.document("quote").await;
    let not_a_tier = w.add(&quote, package("1200")).await;
    let expected = refused("line.quantity", "package_quantity_not_a_tier");
    assert_eq!(fields(not_a_tier), expected);
    let bare = LineInput {
        tiers: None,
        ..package("1000")
    };
    let expected = refused("line.tiers", "package_needs_tiers");
    assert_eq!(fields(w.add(&quote, bare).await), expected);
    let lines: i64 = sqlx::query_scalar("SELECT count(*) FROM document_lines")
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(lines, 0);
    w.drop().await;
}

#[tokio::test]
async fn e3_unit_mode_lines_and_frozen_totals_are_unchanged() {
    let w = World::new().await;
    let invoice = w.document("invoice").await;
    let staffel = LineInput {
        tiers: tiers(&[("100", "0.90"), ("1000", "0.75")]),
        ..LineInput::item("Bolts", "250", "piece", "1.00", vat())
    };
    let document = w.add(&invoice, staffel).await.unwrap();
    let line = &document.lines[0];
    assert_eq!(line.tier_mode, TierMode::Unit);
    assert_eq!(line.net, "225.00");
    assert_eq!(line.effective_unit_price, "0.9");
    assert_eq!(line.next_tier, Some(tier("1000", "0.75")));
    let sql = "INSERT INTO document_lines (organization_id, document_id, position, description, \
               quantity, unit, unit_price, vat_category, vat_basis_points) \
               SELECT organization_id, id, 2, 'Old', 3, 'hour', 12.50, 'S', 2100 \
               FROM documents WHERE id = $1";
    assert_eq!(w.sql(sql, invoice.id).await, Ok(()));
    let frozen = w.issue(invoice.id).await;
    let expected = json!({
        "lines_net": "262.50", "allowance_total": "0.00", "tax_exclusive": "262.50",
        "vat_total": "55.13", "payable": "317.63", "optional_net": "0.00",
        "breakdown": [{ "category": "S", "basis_points": 2100, "lines_net": "262.50",
            "allowance": "0.00", "taxable": "262.50", "tax": "55.13" }],
    });
    assert_eq!(frozen, expected);
    let defaults: (String, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT tier_mode, details, period_start::text FROM document_lines WHERE position = 2",
    )
    .fetch_one(w.db().pool())
    .await
    .unwrap();
    assert_eq!(defaults, ("unit".to_string(), None, None));
    w.drop().await;
}

#[tokio::test]
async fn e4_period_rules() {
    let w = World::new().await;
    let quote = w.document("quote").await;
    let march = LineInput {
        period: period(Some("2026-03-01"), Some("2026-03-31"), Some("Periode")),
        ..LineInput::item("Rent", "1", "month", "500.00", vat())
    };
    let document = w.add(&quote, march.clone()).await.unwrap();
    let expected = LinePeriod {
        start: "2026-03-01".into(),
        end: Some("2026-03-31".into()),
        label: Some("Periode".into()),
    };
    assert_eq!(document.lines[0].period, Some(expected));
    let cases = [
        (
            period(Some("2026-03-01"), Some("2026-02-28"), None),
            ("line.period.end", "period_end_before_start"),
        ),
        (
            period(None, None, Some("Periode")),
            ("line.period.label", "period_label_needs_date"),
        ),
        (
            period(Some("2026-02-31"), None, None),
            ("line.period.start", "invalid_date"),
        ),
    ];
    for (input, (field, code)) in cases {
        let line = LineInput {
            period: input,
            ..march.clone()
        };
        assert_eq!(fields(w.add(&document, line).await), refused(field, code));
    }
    let single = LineInput {
        period: period(Some("2026-03-05"), None, None),
        ..march.clone()
    };
    let document = w.add(&document, single).await.unwrap();
    let expected = LinePeriod {
        start: "2026-03-05".into(),
        end: None,
        label: None,
    };
    assert_eq!(document.lines[1].period, Some(expected));
    w.drop().await;
}

#[tokio::test]
async fn e5_details_have_a_limit_and_issued_lines_stay_fixed() {
    let w = World::new().await;
    let invoice = w.document("invoice").await;
    let longest = LineInput {
        details: Some("d".repeat(4000)),
        ..LineInput::item("Design", "1", "set", "80.00", vat())
    };
    let document = w.add(&invoice, longest.clone()).await.unwrap();
    assert_eq!(document.lines[0].details, Some("d".repeat(4000)));
    let too_long = LineInput {
        details: Some("d".repeat(4001)),
        ..longest.clone()
    };
    let expected = refused("line.details", "invalid_length");
    assert_eq!(fields(w.add(&document, too_long).await), expected);
    w.issue(invoice.id).await;
    let changes = [
        LineInput {
            details: Some("Other".into()),
            ..longest.clone()
        },
        LineInput {
            period: period(Some("2026-03-01"), None, None),
            ..longest.clone()
        },
    ];
    for line in changes {
        let update = UpdateLine {
            id: document.id,
            expected_version: document.version,
            line_id: document.lines[0].id,
            line,
        };
        assert_eq!(w.run(update).await.unwrap_err().code(), "not_editable");
    }
    for sql in [
        "UPDATE document_lines SET details = 'x' WHERE document_id = $1",
        "UPDATE document_lines SET period_start = DATE '2026-03-01' WHERE document_id = $1",
        "UPDATE document_lines SET tier_mode = 'package' WHERE document_id = $1",
    ] {
        let message = w.sql(sql, invoice.id).await.unwrap_err();
        assert!(message.contains("immutable:"), "{message}");
    }
    w.drop().await;
}

#[test]
fn a_discount_line_has_no_period_and_no_package() {
    let discount = LineInput {
        kind: Some("discount".into()),
        details: Some("Loyal client".into()),
        ..LineInput::item("Discount", "1", "piece", "-5.00", vat())
    };
    let valid = validate_line_for(Some(documents::DocumentKind::Invoice), &discount).unwrap();
    assert_eq!(valid.details, Some("Loyal client".into()));
    let dated = LineInput {
        period: period(Some("2026-03-01"), None, None),
        ..discount.clone()
    };
    let expected = refused("line.period", "period_not_allowed");
    assert_eq!(
        fields(validate_line_for(
            Some(documents::DocumentKind::Invoice),
            &dated
        )),
        expected
    );
    let packaged = LineInput {
        tier_mode: Some(TierMode::Package),
        ..discount
    };
    let expected = refused("line.tiers", "package_needs_tiers");
    assert_eq!(
        fields(validate_line_for(
            Some(documents::DocumentKind::Invoice),
            &packaged
        )),
        expected
    );
}
