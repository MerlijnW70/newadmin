#![cfg(test)]

use commands::batch::PERMISSION_DENIED;
use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat};
use invoicing::{AcceptQuote, DeclineQuote, IssueInvoice, SendQuote};
use kernel::UserId;
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, Permission, TenantId};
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
        kind: kind.map(String::from),
        ..LineInput::item(
            "Work",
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

fn header(client_id: Uuid) -> HeaderInput {
    HeaderInput {
        client_id,
        locale: None,
        discount_basis_points: None,
        notes: None,
        buyer_reference: None,
        subject: None,
        intro: None,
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
        panic!("expected Err(AppError::Validation), got {result:?}")
    };
    fields
        .into_iter()
        .map(|f| (f.field, f.code.as_str()))
        .collect()
}

fn pairs(expected: &[(&str, &'static str)]) -> Found {
    expected.iter().map(|(f, c)| (f.to_string(), *c)).collect()
}

fn code<T: std::fmt::Debug>(result: AppResult<T>) -> &'static str {
    result.unwrap_err().code().as_str()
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

fn send(document: &Document, date: Option<&str>, valid_days: Option<u16>) -> SendQuote {
    SendQuote {
        id: document.id,
        expected_version: document.version,
        issue_date: date.map(String::from),
        valid_days,
    }
}

fn accept(document: &Document) -> AcceptQuote {
    AcceptQuote {
        id: document.id,
        expected_version: document.version,
        signer_name: "Ann Example".into(),
        signer_email: None,
        include_optional: None,
        quantities: None,
        allow_expired: Some(true),
    }
}

fn decline(document: &Document) -> DeclineQuote {
    DeclineQuote {
        id: document.id,
        expected_version: document.version,
    }
}

impl World {
    async fn quote(&self, client: Uuid) -> Document {
        self.draft("quote", client, &[line("100.00", None)]).await
    }
}

#[test]
fn command_metadata_is_fixed() {
    assert_eq!(IssueInvoice::NAME, "documents.issue");
    assert_eq!(SendQuote::NAME, "documents.send_quote");
    assert_eq!(AcceptQuote::NAME, "documents.accept_quote");
    assert_eq!(DeclineQuote::NAME, "documents.decline_quote");
    assert_eq!(IssueInvoice::PERMISSION, Permission::InvoicesIssue);
    assert_eq!(SendQuote::PERMISSION, Permission::DocumentsWrite);
    assert_eq!(AcceptQuote::PERMISSION, Permission::DocumentsWrite);
    assert_eq!(DeclineQuote::PERMISSION, Permission::DocumentsWrite);
}

#[tokio::test]
async fn e7_quotes_are_sent_then_accepted_or_declined() {
    let w = World::new().await;
    let mut without_iban = complete();
    without_iban.iban = None;
    w.profile(without_iban).await;
    let client = w.client("Buyer Test BV").await;
    let draft = w.quote(client).await;
    let sent = w.run(send(&draft, Some("2026-03-02"), Some(14))).await;
    let sent = sent.unwrap();
    assert_eq!(sent.number.as_deref(), Some("O-2026-0001"));
    assert_eq!(sent.status, documents::DocumentStatus::Sent);
    assert_eq!(sent.version, draft.version + 1);
    assert_eq!(sent.issue_date.as_deref(), Some("2026-03-02"));
    assert_eq!(sent.valid_until.as_deref(), Some("2026-03-16"));
    assert_eq!(sent.due_date, None);
    assert!(sent.issued_at.is_some());
    let seller = sent.seller.clone().unwrap();
    assert_eq!(
        (seller.legal_name.as_str(), seller.iban),
        ("Seller Test BV", None)
    );
    assert_eq!(sent.buyer.clone().unwrap().name, "Buyer Test BV");
    assert_eq!(code(w.run(accept(&draft)).await), "stale_version");
    let accepted = w.run(accept(&sent)).await.unwrap();
    assert_eq!(
        (accepted.status, accepted.version),
        (documents::DocumentStatus::Accepted, sent.version + 1)
    );
    assert_eq!(accepted.number, sent.number);
    assert_eq!(code(w.run(decline(&accepted)).await), "invalid_transition");
    assert_eq!(code(w.run(accept(&accepted)).await), "invalid_transition");
    let second = w.quote(client).await;
    assert_eq!(code(w.run(accept(&second)).await), "invalid_transition");
    assert_eq!(code(w.run(decline(&second)).await), "invalid_transition");
    let second = w
        .run(send(&second, Some("2026-03-02"), None))
        .await
        .unwrap();
    assert_eq!(second.number.as_deref(), Some("O-2026-0002"));
    assert_eq!(second.valid_until.as_deref(), Some("2026-04-01"));
    let declined = w.run(decline(&second)).await.unwrap();
    assert_eq!(declined.status, documents::DocumentStatus::Declined);
    assert_eq!(code(w.run(accept(&declined)).await), "invalid_transition");
    let ghost = AcceptQuote {
        id: Uuid::new_v4(),
        expected_version: 1,
        signer_name: "Ann Example".into(),
        signer_email: None,
        include_optional: None,
        quantities: None,
        allow_expired: Some(true),
    };
    assert_eq!(w.run(ghost).await.unwrap_err(), AppError::NotFound);
    let audit = w.audit("documents.send_quote").await;
    let output = serde_json::to_value(&sent).unwrap();
    let input = json!({ "id": draft.id, "expected_version": draft.version,
                        "issue_date": "2026-03-02", "valid_days": 14 });
    assert_eq!(
        audit[0],
        ("ok".into(), json!({ "input": input, "output": output }))
    );
    let decisions = w.audit("documents.accept_quote").await;
    let plain = json!({ "id": sent.id, "expected_version": sent.version,
                        "signer_name": "Ann Example", "signer_email": null,
                        "include_optional": null, "quantities": null, "allow_expired": true });
    let output = serde_json::to_value(&accepted).unwrap();
    let recorded = json!({ "input": plain, "output": output });
    assert!(
        decisions.contains(&("ok".into(), recorded)),
        "{decisions:?}"
    );
    w.drop().await;
}

#[tokio::test]
async fn e7_send_quote_refusals_and_quote_rules() {
    let w = World::new().await;
    let client = w.client("Buyer Test BV").await;
    let invoice = w.invoice(client).await;
    let result = w.run(send(&invoice, Some("2026-03-02"), None)).await;
    assert_eq!(code(result), "invalid_transition");
    let draft = w.quote(client).await;
    let range = pairs(&[("valid_days", "invalid_range")]);
    for days in [0, 366, u16::MAX] {
        let result = w.run(send(&draft, Some("2026-03-02"), Some(days))).await;
        assert_eq!(fields(result), range, "{days}");
    }
    let result = w.run(send(&draft, Some("2999-01-01"), None)).await;
    assert_eq!(fields(result), pairs(&[("issue_date", "invalid_date")]));
    assert_eq!(w.counter("quote").await, None);
    let longest = w.run(send(&draft, Some("2026-03-02"), Some(365))).await;
    assert_eq!(longest.unwrap().valid_until.as_deref(), Some("2027-03-02"));
    let shortest = w.quote(client).await;
    let shortest = w.run(send(&shortest, Some("2026-03-02"), Some(1))).await;
    assert_eq!(shortest.unwrap().valid_until.as_deref(), Some("2026-03-03"));
    let negative = w
        .draft("quote", client, &[line("-10.00", Some("discount"))])
        .await;
    let negative = w
        .run(send(&negative, Some("2026-03-02"), None))
        .await
        .unwrap();
    assert_eq!(negative.totals.payable, "-12.10");
    let empty = w.draft("quote", client, &[]).await;
    let result = w.run(send(&empty, Some("2026-03-02"), None)).await;
    assert_eq!(fields(result), pairs(&[("lines", "empty_document")]));
    let mut nameless = complete();
    nameless.legal_name = None;
    nameless.iban = None;
    w.profile(nameless).await;
    w.archive(client, true).await;
    let blocked = w.run(send(&empty, Some("2026-03-02"), None)).await;
    let expected = pairs(&[
        ("lines", "empty_document"),
        ("client_id", "client_archived"),
        ("profile.legal_name", "required"),
    ]);
    assert_eq!(fields(blocked), expected);
    w.drop().await;
}

#[tokio::test]
async fn quote_dates_follow_earlier_quotes_only() {
    let w = World::new().await;
    let client = w.client("Buyer Test BV").await;
    let invoice = w.invoice(client).await;
    w.run(issue(&invoice, Some("2026-03-20"))).await.unwrap();
    let first = w.quote(client).await;
    w.run(send(&first, Some("2026-03-10"), None)).await.unwrap();
    let second = w.quote(client).await;
    let result = w.run(send(&second, Some("2026-03-09"), None)).await;
    assert_eq!(code(result), "date_before_last_issued");
    let sent = w
        .run(send(&second, Some("2026-03-10"), None))
        .await
        .unwrap();
    assert_eq!(sent.number.as_deref(), Some("O-2026-0002"));
    let late = w.invoice(client).await;
    let result = w.run(issue(&late, Some("2026-03-19"))).await;
    assert_eq!(code(result), "date_before_last_issued");
    w.drop().await;
}

#[tokio::test]
async fn omitted_dates_use_today_in_amsterdam() {
    let w = World::new().await;
    let client = w.client("Buyer Test BV").await;
    let invoice = w.invoice(client).await;
    let issued = w.run(issue(&invoice, None)).await.unwrap();
    let quote = w.quote(client).await;
    let sent = w.run(send(&quote, None, None)).await.unwrap();
    let sql = "SELECT to_char(d, 'YYYY-MM-DD'), to_char(d + 30, 'YYYY-MM-DD') \
               FROM (SELECT (now() AT TIME ZONE 'Europe/Amsterdam')::date AS d) t";
    let query = sqlx::query_as(sql);
    let (today, until): (String, String) = query.fetch_one(w.db().pool()).await.unwrap();
    assert_eq!(issued.issue_date.as_deref(), Some(today.as_str()));
    assert_eq!(sent.issue_date, Some(today));
    assert_eq!(sent.valid_until, Some(until));
    w.drop().await;
}

#[tokio::test]
async fn e6_members_send_and_decide_quotes_readers_and_bookkeepers_do_not() {
    let w = World::new().await;
    let client = w.client("Buyer Test BV").await;
    let quote = w.quote(client).await;
    let denied = AppError::Denied {
        code: PERMISSION_DENIED,
    };
    for role in [R::ReadOnly, R::Bookkeeper] {
        let result = w.run_as(role, send(&quote, Some("2026-03-02"), None)).await;
        assert_eq!(result.unwrap_err(), denied, "{role:?}");
    }
    let sent = w
        .run_as(R::Member, send(&quote, Some("2026-03-02"), None))
        .await;
    let sent = sent.unwrap();
    assert_eq!(sent.number.as_deref(), Some("O-2026-0001"));
    for role in [R::ReadOnly, R::Bookkeeper] {
        let result = w.run_as(role, accept(&sent)).await;
        assert_eq!(result.unwrap_err(), denied, "{role:?}");
        let result = w.run_as(role, decline(&sent)).await;
        assert_eq!(result.unwrap_err(), denied, "{role:?}");
    }
    let accepted = w.run_as(R::Member, accept(&sent)).await.unwrap();
    assert_eq!(accepted.status, documents::DocumentStatus::Accepted);
    w.drop().await;
}
