#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{
    AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat, MoveLine, RemoveLine,
    UpdateHeader, UpdateLine,
};
use invoicing::IssueInvoice;
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId};
use kernel::{UserId, iban::format_iban_display};
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use serde_json::{Value, json};
use sqlx::types::Uuid;

type Found = Vec<(String, &'static str)>;

fn numeric(text: &str) -> String {
    let digit = |c: char| match c {
        '0'..='9' => c.to_string(),
        _ => (u32::from(c) - u32::from('A') + 10).to_string(),
    };
    text.chars().map(digit).collect()
}

fn mod97(digits: &str) -> u64 {
    let mut rest = String::new();
    for chunk in digits.as_bytes().chunks(7) {
        rest.push_str(std::str::from_utf8(chunk).unwrap());
        rest = (rest.parse::<u64>().unwrap() % 97).to_string();
    }
    rest.parse().unwrap()
}

fn iban(country: &str, bban: &str) -> String {
    let check = 98 - mod97(&numeric(&format!("{bban}{country}00")));
    format!("{country}{check:02}{bban}")
}

fn s(value: &str) -> Option<String> {
    Some(value.to_string())
}

fn complete() -> ProfileInput {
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

fn line(price: &str, kind: Option<&str>) -> LineInput {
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

fn header(client_id: Uuid) -> HeaderInput {
    HeaderInput {
        client_id,
        locale: None,
        discount_basis_points: None,
        notes: None,
        buyer_reference: None,
    }
}

fn issue(document: &Document, date: Option<&str>) -> IssueInvoice {
    IssueInvoice {
        id: document.id,
        expected_version: document.version,
        issue_date: date.map(String::from),
    }
}

fn fields<T: std::fmt::Debug>(result: AppResult<T>) -> Found {
    let Err(AppError::Validation { fields }) = result else {
        unreachable!("{result:?}")
    };
    fields.into_iter().map(|f| (f.field, f.code)).collect()
}

fn pairs(expected: &[(&str, &'static str)]) -> Found {
    expected.iter().map(|(f, c)| (f.to_string(), *c)).collect()
}

fn code<T: std::fmt::Debug>(result: AppResult<T>) -> &'static str {
    result.unwrap_err().code()
}

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
}

impl World {
    async fn new() -> World {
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

    async fn profile(&self, profile: ProfileInput) {
        let version = get_profile(self.db(), self.org).await.unwrap().version;
        let update = UpdateProfile {
            expected_version: version,
            profile,
        };
        self.run(update).await.unwrap();
    }

    async fn archive(&self, client: Uuid, archived: bool) {
        let sql = "UPDATE clients SET archived_at = CASE WHEN $2 THEN now() END WHERE id = $1";
        let query = sqlx::query(sql).bind(client).bind(archived);
        query.execute(self.db().pool()).await.unwrap();
    }

    async fn client(&self, name: &str) -> Uuid {
        let sql = "INSERT INTO clients (organization_id, kind, name, street, postal_code, city, \
                   vat_number, coc_number, email, payment_term_days) VALUES \
                   ($1, 'company', $2, 'Klantweg 2', '5678 CD', 'Klantdorp', 'NL000000000B01', \
                   '87654321', 'buyer@example.test', 14) RETURNING id";
        let query = sqlx::query_scalar(sql).bind(self.org.as_uuid()).bind(name);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn draft(&self, kind: &str, client: Uuid, lines: &[LineInput]) -> Document {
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

    async fn invoice(&self, client: Uuid) -> Document {
        self.draft("invoice", client, &[line("100.00", None)]).await
    }

    async fn audit(&self, command: &str) -> Vec<(String, Value)> {
        let sql = "SELECT outcome, input::text FROM audit_log WHERE command = $1 ORDER BY id";
        let query = sqlx::query_as(sql).bind(command);
        let rows: Vec<(String, String)> = query.fetch_all(self.db().pool()).await.unwrap();
        let parse = |(outcome, input): (String, String)| (outcome, serde_json::from_str(&input));
        let rows = rows.into_iter().map(parse);
        rows.map(|(outcome, input)| (outcome, input.unwrap()))
            .collect()
    }

    async fn counter(&self, kind: &str) -> Option<i32> {
        let sql = "SELECT last_value FROM number_counters WHERE kind = $1";
        let query = sqlx::query_scalar(sql).bind(kind);
        query.fetch_optional(self.db().pool()).await.unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

#[tokio::test]
async fn e1_issuing_numbers_dates_and_freezes_the_parties() {
    let w = World::new().await;
    let client = w.client("Buyer Test BV").await;
    let draft = w.invoice(client).await;
    assert_eq!((draft.number.clone(), draft.seller.clone()), (None, None));
    let issued = w.run(issue(&draft, Some("2026-03-02"))).await.unwrap();
    assert_eq!(issued.number.as_deref(), Some("F-2026-0001"));
    assert_eq!(issued.status, "issued");
    assert_eq!(issued.version, draft.version + 1);
    assert_eq!(issued.issue_date.as_deref(), Some("2026-03-02"));
    assert_eq!(issued.due_date.as_deref(), Some("2026-03-16"));
    assert_eq!(issued.valid_until, None);
    assert_eq!(issued.totals.payable, "121.00");
    let issued_at = issued.issued_at.clone().unwrap();
    assert!(
        issued_at.len() == 27 && issued_at.ends_with('Z'),
        "{issued_at}"
    );
    let value = serde_json::to_value(&issued).unwrap();
    let expected_seller = json!({
        "legal_name": "Seller Test BV",
        "address": { "street": "Teststraat 1", "postal_code": "1234 AB",
                     "city": "Teststad", "country_code": "NL" },
        "vat_number": "NL123456789B01", "coc_number": "12345678",
        "iban": format_iban_display(&iban("NL", "ZZZZ0000000001")), "bic": "ZZZZNL2A",
        "email": "billing@example.test", "phone": "+31 20 123",
        "website": "https://example.test",
    });
    assert_eq!(value["seller"], expected_seller);
    let expected_buyer = json!({
        "name": "Buyer Test BV", "kind": "company",
        "address": { "street": "Klantweg 2", "postal_code": "5678 CD",
                     "city": "Klantdorp", "country_code": "NL" },
        "vat_number": "NL000000000B01", "coc_number": "87654321",
        "email": "buyer@example.test",
    });
    assert_eq!(value["buyer"], expected_buyer);
    let fetched = documents::get_document(w.db(), w.org, draft.id).await;
    assert_eq!(fetched.unwrap(), issued);
    let second = w.invoice(client).await;
    let second = w.run(issue(&second, Some("2026-03-02"))).await.unwrap();
    assert_eq!(second.number.as_deref(), Some("F-2026-0002"));
    let page = documents::list_documents(w.db(), w.org, Default::default()).await;
    let summary = page.unwrap().documents.remove(1);
    assert_eq!(summary.number.as_deref(), Some("F-2026-0001"));
    assert_eq!(summary.issue_date.as_deref(), Some("2026-03-02"));
    let audit = w.audit("documents.issue").await;
    let output = json!({ "number": "F-2026-0001", "issue_date": "2026-03-02" });
    let input = json!({ "id": draft.id, "expected_version": draft.version,
                        "issue_date": "2026-03-02" });
    assert_eq!(
        audit[0],
        ("ok".into(), json!({ "input": input, "output": output }))
    );
    w.drop().await;
}

#[tokio::test]
async fn e2_every_blocking_problem_is_reported_at_once_and_consumes_no_number() {
    let w = World::new().await;
    let mut partial = complete();
    partial.iban = None;
    partial.coc_number = None;
    w.profile(partial).await;
    let client = w.client("Archived BV").await;
    let draft = w.invoice(client).await;
    w.archive(client, true).await;
    let expected = pairs(&[
        ("client_id", "client_archived"),
        ("profile.coc_number", "required"),
        ("profile.iban", "required"),
    ]);
    assert_eq!(
        fields(w.run(issue(&draft, Some("2026-03-02"))).await),
        expected
    );
    assert_eq!(w.counter("invoice").await, None);
    let audit = w.audit("documents.issue").await;
    assert_eq!(audit[0].0, "error");
    assert!(audit[0].1.get("output").is_none());
    w.profile(complete()).await;
    w.archive(client, false).await;
    let issued = w.run(issue(&draft, Some("2026-03-02"))).await.unwrap();
    assert_eq!(issued.number.as_deref(), Some("F-2026-0001"));
    let mut empty = ProfileInput::default();
    empty.address.country_code = s("NL");
    w.profile(empty).await;
    let next = w.invoice(client).await;
    let all = pairs(&[
        ("profile.legal_name", "required"),
        ("profile.address.street", "required"),
        ("profile.address.postal_code", "required"),
        ("profile.address.city", "required"),
        ("profile.vat_number", "required"),
        ("profile.coc_number", "required"),
        ("profile.iban", "required"),
    ]);
    assert_eq!(fields(w.run(issue(&next, Some("2026-03-02"))).await), all);
    w.drop().await;
}

#[tokio::test]
async fn e3_refusals_name_the_problem() {
    let w = World::new().await;
    let client = w.client("Buyer Test BV").await;
    let empty = w.draft("invoice", client, &[]).await;
    let result = w.run(issue(&empty, Some("2026-03-02"))).await;
    assert_eq!(fields(result), pairs(&[("lines", "empty_document")]));
    let draft = w.invoice(client).await;
    let invalid = pairs(&[("issue_date", "invalid_date")]);
    for bad in ["2999-01-01", "2026-3-02", "2026-02-30", ""] {
        assert_eq!(
            fields(w.run(issue(&draft, Some(bad))).await),
            invalid,
            "{bad}"
        );
    }
    w.run(issue(&draft, Some("2026-03-10"))).await.unwrap();
    let later = w.invoice(client).await;
    let result = w.run(issue(&later, Some("2026-03-09"))).await;
    assert_eq!(code(result), "date_before_last_issued");
    let same = w.run(issue(&later, Some("2026-03-10"))).await.unwrap();
    assert_eq!(same.number.as_deref(), Some("F-2026-0002"));
    let negative = w
        .draft("invoice", client, &[line("-10.00", Some("discount"))])
        .await;
    let result = w.run(issue(&negative, Some("2026-03-10"))).await;
    assert_eq!(
        fields(result),
        pairs(&[("totals.payable", "negative_total")])
    );
    let zero = [line("10.00", None), line("-10.00", Some("discount"))];
    let zero = w.draft("invoice", client, &zero).await;
    let issued = w.run(issue(&zero, Some("2026-03-10"))).await.unwrap();
    assert_eq!(issued.totals.payable, "0.00");
    let quote = w.draft("quote", client, &[line("1.00", None)]).await;
    let result = w.run(issue(&quote, Some("2026-03-10"))).await;
    assert_eq!(code(result), "invalid_transition");
    let ghost = IssueInvoice {
        id: Uuid::new_v4(),
        ..issue(&quote, None)
    };
    assert_eq!(w.run(ghost).await.unwrap_err(), AppError::NotFound);
    w.drop().await;
}

#[tokio::test]
async fn e4_issued_invoices_are_immutable() {
    let w = World::new().await;
    let client = w.client("Buyer Test BV").await;
    let draft = w.invoice(client).await;
    let issued = w.run(issue(&draft, Some("2026-03-02"))).await.unwrap();
    let (id, version, line_id) = (issued.id, issued.version, issued.lines[0].id);
    let add = AddLine {
        id,
        expected_version: version,
        line: line("1.00", None),
        position: None,
    };
    assert_eq!(code(w.run(add).await), "not_editable");
    let update = UpdateLine {
        id,
        expected_version: version,
        line_id,
        line: line("2.00", None),
    };
    assert_eq!(code(w.run(update).await), "not_editable");
    let remove = RemoveLine {
        id,
        expected_version: version,
        line_id,
    };
    assert_eq!(code(w.run(remove).await), "not_editable");
    let moved = MoveLine {
        id,
        expected_version: version,
        line_id,
        position: 1,
    };
    assert_eq!(code(w.run(moved).await), "not_editable");
    let header = UpdateHeader {
        id,
        expected_version: version,
        header: header(client),
    };
    assert_eq!(code(w.run(header).await), "not_editable");
    let again = w.run(issue(&issued, Some("2026-03-02"))).await;
    assert_eq!(code(again), "not_editable");
    assert_eq!(w.counter("invoice").await, Some(1));
    w.drop().await;
}

#[tokio::test]
async fn e5_snapshots_stay_frozen_after_issuing() {
    let w = World::new().await;
    let client = w.client("Buyer Test BV").await;
    let draft = w.invoice(client).await;
    let issued = w.run(issue(&draft, Some("2026-03-02"))).await.unwrap();
    let sql = "UPDATE clients SET name = 'Renamed BV', city = 'Elders' WHERE id = $1";
    let query = sqlx::query(sql).bind(client);
    query.execute(w.db().pool()).await.unwrap();
    let mut changed = complete();
    changed.legal_name = s("Other Seller BV");
    changed.iban = Some(iban("NL", "ZZZZ0000000002"));
    w.profile(changed).await;
    let fetched = documents::get_document(w.db(), w.org, issued.id).await;
    let fetched = fetched.unwrap();
    assert_eq!(
        (&fetched.seller, &fetched.buyer),
        (&issued.seller, &issued.buyer)
    );
    let seller = fetched.seller.unwrap();
    assert_eq!(seller.legal_name, "Seller Test BV");
    let shown = seller.iban.unwrap();
    let groups: Vec<&str> = shown.split(' ').collect();
    assert_eq!(groups.len(), 5, "{shown}");
    assert!(groups[..4].iter().all(|group| group.len() == 4), "{shown}");
    assert_eq!(shown.replace(' ', ""), iban("NL", "ZZZZ0000000001"));
    assert_eq!(fetched.buyer.unwrap().name, "Buyer Test BV");
    w.drop().await;
}

#[tokio::test]
async fn e6_owners_admins_and_bookkeepers_issue_members_and_readers_do_not() {
    let w = World::new().await;
    let client = w.client("Buyer Test BV").await;
    let draft = w.invoice(client).await;
    let denied = AppError::Denied {
        code: "permission_denied",
    };
    for role in [R::Member, R::ReadOnly] {
        let result = w.run_as(role, issue(&draft, Some("2026-03-02"))).await;
        assert_eq!(result.unwrap_err(), denied, "{role:?}");
    }
    let issued = w
        .run_as(R::Bookkeeper, issue(&draft, Some("2026-03-02")))
        .await;
    assert_eq!(issued.unwrap().number.as_deref(), Some("F-2026-0001"));
    let next = w.invoice(client).await;
    let issued = w.run_as(R::Admin, issue(&next, Some("2026-03-02"))).await;
    assert_eq!(issued.unwrap().number.as_deref(), Some("F-2026-0002"));
    w.drop().await;
}

#[tokio::test]
async fn e8_concurrent_issues_get_distinct_numbers_and_one_version_wins() {
    let w = World::new().await;
    let client = w.client("Buyer Test BV").await;
    let mut drafts = Vec::new();
    for _ in 0..10 {
        drafts.push(w.invoice(client).await);
    }
    let actor = Actor {
        user_id: w.user,
        kind: ActorKind::Human,
    };
    let spawn = |document: &Document| {
        let (db, org, cmd) = (w.db().clone(), w.org, issue(document, Some("2026-03-02")));
        tokio::spawn(async move { execute(&db, actor, org, R::Owner, cmd).await })
    };
    let tasks: Vec<_> = drafts.iter().map(spawn).collect();
    let mut numbers = Vec::new();
    for task in tasks {
        numbers.push(task.await.unwrap().unwrap().number.unwrap());
    }
    numbers.sort();
    let expected: Vec<String> = (1..=10).map(|n| format!("F-2026-{n:04}")).collect();
    assert_eq!(numbers, expected);
    let raced = w.invoice(client).await;
    let tasks = [spawn(&raced), spawn(&raced)];
    let mut outcomes = Vec::new();
    for task in tasks {
        outcomes.push(task.await.unwrap().map(|document| document.number));
    }
    outcomes.sort_by_key(|outcome| outcome.is_err());
    assert_eq!(outcomes[0], Ok(Some("F-2026-0011".into())));
    assert_eq!(outcomes[1].clone().unwrap_err().code(), "stale_version");
    assert_eq!(w.counter("invoice").await, Some(11));
    w.drop().await;
}
