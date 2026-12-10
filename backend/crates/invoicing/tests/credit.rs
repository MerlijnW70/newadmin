#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{
    AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat, RemoveLine, TierInput,
    UpdateLine,
};
use invoicing::{CreditInvoice, IssueInvoice};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, Permission, TenantId};
use kernel::{UserId, iban::format_iban_display};
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use serde_json::{Value, json};
use sqlx::types::Uuid;

fn numeric(text: &str) -> String {
    let digit = |c: char| match c {
        '0'..='9' => c.to_string(),
        _ => (u32::from(c) - u32::from('A') + 10).to_string(),
    };
    text.chars().map(digit).collect()
}

fn iban(bban: &str) -> String {
    let digits = numeric(&format!("{bban}NL00"));
    let rest = digits
        .bytes()
        .fold(0, |rest, digit| (rest * 10 + u64::from(digit - b'0')) % 97);
    format!("NL{:02}{bban}", 98 - rest)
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
        iban: Some(iban("ZZZZ0000000001")),
        ..ProfileInput::default()
    }
}

fn line(description: &str, price: &str, basis_points: u32) -> LineInput {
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

fn two_lines() -> [LineInput; 2] {
    [line("Design", "100.00", 2100), line("Print", "50.00", 900)]
}

fn issue(document: &Document, date: &str) -> IssueInvoice {
    IssueInvoice {
        id: document.id,
        expected_version: document.version,
        issue_date: Some(date.into()),
    }
}

fn credit(document: &Document) -> CreditInvoice {
    CreditInvoice {
        id: document.id,
        expected_version: document.version,
    }
}

fn code<T: std::fmt::Debug>(result: AppResult<T>) -> &'static str {
    result.unwrap_err().code()
}

fn fields<T: std::fmt::Debug>(result: AppResult<T>) -> Vec<(String, &'static str)> {
    let Err(AppError::Validation { fields }) = result else {
        unreachable!("{result:?}")
    };
    fields.into_iter().map(|f| (f.field, f.code)).collect()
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

    async fn draft(&self, kind: &str, header: HeaderInput, lines: &[LineInput]) -> Document {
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

    fn header(&self) -> HeaderInput {
        HeaderInput {
            client_id: self.client,
            locale: None,
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
        }
    }

    async fn issued(&self, lines: &[LineInput]) -> Document {
        let draft = self.draft("invoice", self.header(), lines).await;
        self.run(issue(&draft, "2026-03-02")).await.unwrap()
    }

    async fn get(&self, id: Uuid) -> Document {
        documents::get_document(self.db(), self.org, id)
            .await
            .unwrap()
    }

    async fn remove(&self, document: &Document, index: usize) -> Document {
        let remove = RemoveLine {
            id: document.id,
            expected_version: document.version,
            line_id: document.lines[index].id,
        };
        self.run(remove).await.unwrap()
    }

    async fn audit(&self, command: &str) -> Vec<Value> {
        let sql = "SELECT input::text FROM audit_log WHERE command = $1 AND outcome = 'ok'";
        let query = sqlx::query_scalar(sql).bind(command);
        let rows: Vec<String> = query.fetch_all(self.db().pool()).await.unwrap();
        rows.iter()
            .map(|r| serde_json::from_str(r).unwrap())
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
async fn e1_a_full_credit_reverses_the_invoice() {
    let w = World::new().await;
    let invoice = w.issued(&two_lines()).await;
    assert_eq!(invoice.number.as_deref(), Some("F-2026-0001"));
    assert_eq!(invoice.totals.payable, "175.50");
    assert_eq!(
        (
            invoice.credited_total.as_deref(),
            invoice.open_total.as_deref()
        ),
        (Some("0.00"), Some("175.50"))
    );
    let draft = w.run(credit(&invoice)).await.unwrap();
    assert_eq!(
        (draft.kind.as_str(), draft.status.as_str()),
        ("credit_note", "draft")
    );
    let quantities: Vec<_> = draft.lines.iter().map(|l| l.quantity.as_str()).collect();
    assert_eq!(quantities, ["-1", "-1"]);
    let kept: Vec<_> = draft
        .lines
        .iter()
        .map(|l| (l.position, l.description.as_str(), l.unit_price.as_str()))
        .collect();
    assert_eq!(kept, [(1, "Design", "100"), (2, "Print", "50")]);
    assert_eq!(draft.lines[1].vat, invoice.lines[1].vat);
    assert_eq!(draft.totals.payable, "-175.50");
    let related = serde_json::to_value(&draft.related).unwrap();
    let expected = json!({ "id": invoice.id, "kind": "invoice", "number": "F-2026-0001", "issue_date": "2026-03-02",
                           "relation": "credits" });
    assert_eq!(related, expected);
    assert_eq!(
        (draft.client_id, draft.number.clone()),
        (invoice.client_id, None)
    );
    assert!(draft.credit_notes.is_empty());
    assert_eq!((&draft.credited_total, &draft.open_total), (&None, &None));
    let unchanged = w.get(invoice.id).await;
    assert_eq!(unchanged.version, invoice.version);
    assert_eq!(unchanged.credit_notes[0].status, "draft");
    assert_eq!(unchanged.credited_total.as_deref(), Some("0.00"));
    let issued = w.run(issue(&draft, "2026-03-02")).await.unwrap();
    assert_eq!(issued.number.as_deref(), Some("C-2026-0001"));
    assert_eq!(
        (issued.status.as_str(), issued.due_date.clone()),
        ("issued", None)
    );
    assert_eq!(issued.valid_until, None);
    let after = w.get(invoice.id).await;
    assert_eq!(after.credited_total.as_deref(), Some("-175.50"));
    assert_eq!(after.open_total.as_deref(), Some("0.00"));
    let entries = serde_json::to_value(&after.credit_notes).unwrap();
    let expected = json!([{ "id": draft.id, "number": "C-2026-0001", "status": "issued",
                            "payable": "-175.50" }]);
    assert_eq!(entries, expected);
    assert_eq!(after.version, invoice.version);
    let output = json!({ "credit_note_id": draft.id });
    assert_eq!(
        w.audit("documents.credit_invoice").await[0]["output"],
        output
    );
    w.drop().await;
}

#[tokio::test]
async fn e1_credits_copy_the_header_and_tiers() {
    let w = World::new().await;
    let header = HeaderInput {
        locale: s("en"),
        discount_basis_points: Some(1000),
        notes: s("Order 7"),
        ..w.header()
    };
    let mut tiered = line("Paper", "1.00", 2100);
    tiered.quantity = "250".into();
    tiered.tiers = Some(vec![TierInput {
        from_quantity: "100".into(),
        unit_price: "0.90".into(),
    }]);
    let draft = w.draft("invoice", header, &[tiered]).await;
    let invoice = w.run(issue(&draft, "2026-03-02")).await.unwrap();
    let note = w.run(credit(&invoice)).await.unwrap();
    assert_eq!(note.locale, invoice.locale);
    assert_eq!(note.discount_basis_points, Some(1000));
    assert_eq!(note.notes.as_deref(), Some("Order 7"));
    assert_eq!(note.lines[0].tiers, invoice.lines[0].tiers);
    assert_eq!(note.lines[0].quantity, "-250");
    assert_eq!(note.lines[0].unit, invoice.lines[0].unit);
    assert_eq!(note.lines[0].kind, "item");
    assert_eq!(invoice.totals.payable, "245.03");
    assert_eq!(note.totals.payable, "-245.03");
    let second = w.run(credit(&invoice)).await.unwrap();
    assert_ne!(second.id, note.id);
    assert_eq!(w.get(invoice.id).await.credit_notes.len(), 2);
    w.drop().await;
}

#[tokio::test]
async fn e2_partial_credits_stay_within_the_invoice() {
    let w = World::new().await;
    let invoice = w.issued(&two_lines()).await;
    let partial = w.run(credit(&invoice)).await.unwrap();
    let partial = w.remove(&partial, 0).await;
    assert_eq!(partial.totals.payable, "-54.50");
    let issued = w.run(issue(&partial, "2026-03-03")).await.unwrap();
    assert_eq!(issued.number.as_deref(), Some("C-2026-0001"));
    let after = w.get(invoice.id).await;
    assert_eq!(after.credited_total.as_deref(), Some("-54.50"));
    assert_eq!(after.open_total.as_deref(), Some("121.00"));
    let full = w.run(credit(&invoice)).await.unwrap();
    assert_eq!(
        code(w.run(issue(&full, "2026-03-03")).await),
        "exceeds_invoice"
    );
    assert_eq!(w.counter("credit_note").await, Some(1));
    let positive = w.run(credit(&invoice)).await.unwrap();
    let update = UpdateLine {
        id: positive.id,
        expected_version: positive.version,
        line_id: positive.lines[0].id,
        line: line("Design", "100.00", 2100),
    };
    let positive = w.run(update).await.unwrap();
    assert_eq!(positive.totals.payable, "66.50");
    let result = w.run(issue(&positive, "2026-03-03")).await;
    assert_eq!(
        fields(result),
        [("totals.payable".into(), "positive_total")]
    );
    let empty = w.run(credit(&invoice)).await.unwrap();
    let empty = w.remove(&w.remove(&empty, 0).await, 0).await;
    let result = w.run(issue(&empty, "2026-03-03")).await;
    assert_eq!(fields(result), [("lines".into(), "empty_document")]);
    let rest = w.run(credit(&invoice)).await.unwrap();
    let rest = w.remove(&rest, 1).await;
    let rest = w.run(issue(&rest, "2026-03-03")).await.unwrap();
    assert_eq!(rest.number.as_deref(), Some("C-2026-0002"));
    let after = w.get(invoice.id).await;
    assert_eq!(after.open_total.as_deref(), Some("0.00"));
    assert_eq!(after.credit_notes.len(), 5);
    let late = w.run(issue(&w.get(full.id).await, "2026-03-02")).await;
    assert_eq!(code(late), "date_before_last_issued");
    w.drop().await;
}

#[tokio::test]
async fn e3_only_issued_invoices_are_credited() {
    let w = World::new().await;
    let draft = w.draft("invoice", w.header(), &two_lines()).await;
    assert_eq!(code(w.run(credit(&draft)).await), "invalid_transition");
    let quote = w.draft("quote", w.header(), &two_lines()).await;
    assert_eq!(code(w.run(credit(&quote)).await), "invalid_transition");
    let invoice = w.issued(&two_lines()).await;
    let stale = CreditInvoice {
        expected_version: invoice.version - 1,
        ..credit(&invoice)
    };
    assert_eq!(code(w.run(stale).await), "stale_version");
    let ghost = CreditInvoice {
        id: Uuid::new_v4(),
        ..credit(&invoice)
    };
    assert_eq!(w.run(ghost).await.unwrap_err(), AppError::NotFound);
    let denied = AppError::Denied {
        code: "permission_denied",
    };
    assert_eq!(w.run_as(R::Member, credit(&invoice)).await, Err(denied));
    let note = w.run_as(R::Bookkeeper, credit(&invoice)).await.unwrap();
    assert_eq!(CreditInvoice::NAME, "documents.credit_invoice");
    assert_eq!(CreditInvoice::PERMISSION, Permission::InvoicesIssue);
    let again = w.run(issue(&note, "2026-03-02")).await.unwrap();
    assert_eq!(code(w.run(credit(&again)).await), "invalid_transition");
    assert_eq!(w.get(invoice.id).await.version, invoice.version);
    w.drop().await;
}

#[tokio::test]
async fn e4_credit_notes_carry_the_invoice_snapshots() {
    let w = World::new().await;
    let invoice = w.issued(&two_lines()).await;
    let sql = "UPDATE clients SET name = 'Renamed BV' WHERE id = $1";
    let query = sqlx::query(sql).bind(w.client);
    query.execute(w.db().pool()).await.unwrap();
    let mut changed = complete();
    changed.legal_name = s("Other Seller BV");
    w.profile(changed).await;
    let draft = w.run(credit(&invoice)).await.unwrap();
    let mut partial = complete();
    partial.iban = None;
    w.profile(partial).await;
    let refused = w.run(issue(&draft, "2026-03-02")).await;
    assert_eq!(fields(refused), [("profile.iban".into(), "required")]);
    let mut changed = complete();
    changed.legal_name = s("Other Seller BV");
    w.profile(changed).await;
    let issued = w.run(issue(&draft, "2026-03-02")).await.unwrap();
    assert_eq!(issued.buyer.as_ref().unwrap().name, "Buyer Test BV");
    assert_eq!(
        (&issued.seller, &issued.buyer),
        (&invoice.seller, &invoice.buyer)
    );
    let shown = issued.seller.unwrap().iban.unwrap();
    assert_eq!(shown, format_iban_display(&iban("ZZZZ0000000001")));
    w.drop().await;
}

#[tokio::test]
async fn e7_concurrent_credit_issues_cannot_both_pass() {
    let w = World::new().await;
    let invoice = w.issued(&two_lines()).await;
    let mut drafts = Vec::new();
    for _ in 0..2 {
        let draft = w.run(credit(&invoice)).await.unwrap();
        drafts.push(w.remove(&draft, 1).await);
    }
    let actor = Actor {
        user_id: w.user,
        kind: ActorKind::Human,
    };
    let spawn = |document: &Document| {
        let (db, org, cmd) = (w.db().clone(), w.org, issue(document, "2026-03-02"));
        tokio::spawn(async move { execute(&db, actor, org, R::Owner, cmd).await })
    };
    let tasks: Vec<_> = drafts.iter().map(spawn).collect();
    let mut outcomes = Vec::new();
    for task in tasks {
        outcomes.push(task.await.unwrap().map(|document| document.number));
    }
    outcomes.sort_by_key(|outcome| outcome.is_err());
    assert_eq!(outcomes[0], Ok(Some("C-2026-0001".into())));
    assert_eq!(outcomes[1].clone().unwrap_err().code(), "exceeds_invoice");
    let after = w.get(invoice.id).await;
    assert_eq!(after.open_total.as_deref(), Some("54.50"));
    assert_eq!(w.counter("credit_note").await, Some(1));
    w.drop().await;
}

#[tokio::test]
async fn r1_a_credit_note_always_references_an_invoice() {
    let w = World::new().await;
    let pool = w.db().pool();
    let insert = |relation: Option<&'static str>, related: Option<Uuid>| {
        sqlx::query(
            "INSERT INTO documents (organization_id, kind, client_id, locale, relation, \
             related_document_id) VALUES ($1, 'credit_note', $2, 'nl', $3, $4)",
        )
        .bind(w.org.as_uuid())
        .bind(w.client)
        .bind(relation)
        .bind(related)
    };
    let constraint = |error: sqlx::Error| {
        let sqlx::Error::Database(error) = error else {
            unreachable!()
        };
        error.constraint().map(String::from)
    };
    let bare = insert(None, None).execute(pool).await.unwrap_err();
    let expected = Some("documents_credit_note_relation_check".to_string());
    assert_eq!(constraint(bare), expected);
    let invoice = w.issued(&two_lines()).await;
    let half = insert(Some("credits"), None)
        .execute(pool)
        .await
        .unwrap_err();
    assert_eq!(
        constraint(half),
        Some("documents_relation_pair_check".into())
    );
    let wrong = insert(Some("converted_from"), Some(invoice.id));
    assert_eq!(constraint(wrong.execute(pool).await.unwrap_err()), expected);
    insert(Some("credits"), Some(invoice.id))
        .execute(pool)
        .await
        .unwrap();
    w.drop().await;
}
