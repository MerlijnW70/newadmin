#![cfg(test)]

pub mod support;

use ai::demo::DEMO_TEXT_NL;
use ai::{
    ChatOutcome, DemoProvider, Mode, NOTHING_TO_RECONCILE, Provider, reconcile_message,
    reconcile_statement, to_api,
};
use config::AiSettings;
use db::{Db, TestDb};
use kernel::{AppError, AppResult, Locale, MembershipRole as R, TenantId, UserId};
use serde_json::{Value, json};
use support::{Scripted, end, tool_use};
use uuid::Uuid;

const ACCOUNT: &str = "BE68539007547034";
const PAYER: &str = "DE89370400440532013000";
const PAYEE: &str = "FR1420041010050500013M02606";
const SECRETS: [&str; 6] = [
    "Fictional Bakery BV",
    "Fictional Studio",
    PAYER,
    PAYEE,
    "Invoice F-2026-0001",
    "Order 77 workshop",
];

async fn one(db: &Db, sql: &str) -> Uuid {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    owner: UserId,
    english: UserId,
    invoice: Uuid,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db();
        let sql = "INSERT INTO organizations (name, slug, default_locale) \
                   VALUES ('Fictional Ledger BV', 'fictional-ledger', 'en') RETURNING id";
        let org = one(db, sql).await;
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Beta', 'beta') RETURNING id";
        let other = one(db, sql).await;
        let mut users = Vec::new();
        for (email, locale) in [("ann", "nl"), ("rob", "en")] {
            let sql = format!(
                "WITH u AS (INSERT INTO users (email, display_name, locale) \
                 VALUES ('{email}@x.test', 'U', '{locale}') RETURNING id) \
                 INSERT INTO memberships (organization_id, user_id, role) \
                 SELECT '{org}', id, 'owner' FROM u RETURNING user_id"
            );
            users.push(UserId::from_uuid(one(db, &sql).await));
        }
        let sql = format!(
            "WITH c AS (INSERT INTO clients (organization_id, kind, name) \
             VALUES ('{org}', 'company', 'Fictional Bakery BV') RETURNING id, organization_id) \
             INSERT INTO documents (organization_id, kind, status, client_id, locale, number, \
             issue_date, seller, buyer, source_tax_exclusive, source_vat_total, source_payable) \
             SELECT organization_id, 'invoice', 'imported', id, 'nl', 'F-2026-0001', \
             DATE '2026-01-05', '{{}}'::jsonb, '{{}}'::jsonb, 150, 0, 150 FROM c RETURNING id"
        );
        let invoice = one(db, &sql).await;
        World {
            org: TenantId::from_uuid(org),
            other: TenantId::from_uuid(other),
            owner: users[0],
            english: users[1],
            invoice,
            test_db,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn statement(&self, org: TenantId, reference: &str) -> Uuid {
        let sql = format!(
            "INSERT INTO bank_statements (organization_id, account_iban, statement_ref, \
             file_sha256, imported_by) VALUES ('{}', '{ACCOUNT}', '{reference}', \
             repeat('b', 64), '{}') RETURNING id",
            org.as_uuid(),
            self.owner.as_uuid()
        );
        one(self.db(), &sql).await
    }

    async fn transaction(&self, statement: Uuid, position: i32, row: (&str, &str, &str, &str)) {
        let (amount, name, iban, remittance) = row;
        let sql = "INSERT INTO bank_transactions (organization_id, statement_id, position, \
                   booking_date, amount, counterparty_name, counterparty_iban, remittance, \
                   bank_ref) SELECT organization_id, id, $2, DATE '2026-01-15', $3::numeric, $4, \
                   $5, $6, 'BANKREF-1' FROM bank_statements WHERE id = $1";
        sqlx::query(sql)
            .bind(statement)
            .bind(position)
            .bind(amount)
            .bind(name)
            .bind(iban)
            .bind(remittance)
            .execute(self.db().pool())
            .await
            .unwrap();
    }

    async fn mixed(&self) -> Uuid {
        let statement = self.statement(self.org, "S-1").await;
        let exact = (
            "150.00",
            "Fictional Bakery BV",
            PAYER,
            "Invoice F-2026-0001",
        );
        self.transaction(statement, 1, exact).await;
        let open = ("77.00", "Fictional Studio", PAYEE, "Order 77 workshop");
        self.transaction(statement, 2, open).await;
        statement
    }

    async fn reconcile(
        &self,
        provider: &dyn Provider,
        user: UserId,
        (org, role): (TenantId, R),
        statement: Uuid,
    ) -> AppResult<ChatOutcome> {
        let settings = AiSettings {
            max_tokens: 4096,
            ..AiSettings::default()
        };
        reconcile_statement(self.db(), provider, &settings, user, org, role, statement).await
    }

    async fn execute(&self, sql: &str, statement: Uuid) {
        sqlx::query(sql)
            .bind(statement)
            .bind(self.owner.as_uuid())
            .execute(self.db().pool())
            .await
            .unwrap();
    }

    async fn scalar(&self, sql: &str) -> Value {
        let text: String = sqlx::query_scalar(sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap();
        serde_json::from_str(&text).unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn conflict() -> AppError {
    AppError::Conflict {
        code: NOTHING_TO_RECONCILE,
        message: "The bank statement has no unmatched transactions without an exact match".into(),
    }
}

fn text_of(request: &ai::MessagesRequest) -> String {
    serde_json::to_string(request).unwrap()
}

#[test]
fn r4_the_message_holds_only_the_count_and_the_statement_id() {
    let id = Uuid::from_u128(42);
    assert_eq!(
        reconcile_message(Locale::En, 3, id),
        format!(
            "Reconcile the 3 unmatched transactions of bank statement {id} that have no exact \
             match."
        )
    );
    assert_eq!(
        reconcile_message(Locale::Nl, 1, id),
        format!(
            "Stem de 1 niet-gematchte transacties van bankafschrift {id} af die geen exacte \
             match hebben."
        )
    );
}

#[tokio::test]
async fn e4_the_model_sees_counterparty_data_only_through_tool_results() {
    let w = World::new().await;
    let statement = w.mixed().await;
    let list = json!({ "statement_id": statement, "status": "unmatched" });
    let pay = json!({ "document_id": w.invoice, "amount": "77.00", "paid_on": "2026-01-15", "method": "bank_transfer", "reference": "BANKREF-1" });
    let link = json!({ "transaction_id": Uuid::from_u128(1), "payment_ids": [{ "$step": 0, "$pointer": "/id" }] });
    let script = Scripted::new(vec![
        tool_use("tu_1", &to_api("bank.list_transactions"), list),
        tool_use("tu_2", &to_api("payments.record"), pay),
        tool_use("tu_3", &to_api("bank.match_transaction"), link),
        end(&["Proposed one payment and one match."]),
    ]);
    let outcome = w
        .reconcile(&script, w.owner, (w.org, R::Owner), statement)
        .await
        .unwrap();
    let requests = script.requests();
    assert_eq!(requests.len(), 4);
    let message = reconcile_message(Locale::Nl, 1, statement);
    assert_eq!(
        requests[0].messages[0].content,
        [json!({ "type": "text", "text": message })]
    );
    assert!(requests[0].system.lines().any(|l| l == "locale: nl"));
    let first = text_of(&requests[0]);
    for secret in SECRETS {
        assert!(!first.contains(secret), "{secret}");
    }
    let second = text_of(&requests[1]);
    for secret in SECRETS {
        assert!(second.contains(secret), "{secret}");
    }
    let proposal = outcome.proposal.unwrap();
    assert_eq!(proposal.origin, "chat");
    assert_eq!(proposal.model.as_deref(), Some("scripted-model"));
    assert_eq!(proposal.status, "pending");
    let tools: Vec<&str> = proposal.steps.iter().map(|s| s.tool.as_str()).collect();
    assert_eq!(tools, ["payments.record", "bank.match_transaction"]);
    let usage = w
        .scalar("SELECT json_agg(json_build_array(id, rounds))::text FROM ai_usage")
        .await;
    assert_eq!(usage, json!([[proposal.usage_id, 4]]));
    assert_eq!(outcome.mode, Mode::Live);
    assert_eq!(outcome.reply, "Proposed one payment and one match.");
    w.drop().await;
}

#[tokio::test]
async fn r4_english_users_get_an_english_message_and_every_open_transaction_counts() {
    let w = World::new().await;
    let statement = w.mixed().await;
    let sql = "INSERT INTO bank_transactions (organization_id, statement_id, position, \
               booking_date, amount, bank_ref) SELECT organization_id, id, 2 + n, \
               DATE '2026-01-16', 1000 + n, 'BANKREF-2' FROM bank_statements, \
               generate_series(1, 200) AS n WHERE id = $1";
    let query = sqlx::query(sql).bind(statement);
    query.execute(w.db().pool()).await.unwrap();
    let script = Scripted::new(vec![end(&["Nothing adds up."])]);
    let outcome = w
        .reconcile(&script, w.english, (w.org, R::Admin), statement)
        .await
        .unwrap();
    let message = reconcile_message(Locale::En, 201, statement);
    let request = &script.requests()[0];
    assert_eq!(
        request.messages[0].content,
        [json!({ "type": "text", "text": message })]
    );
    assert_eq!(
        (outcome.proposal, outcome.reply.as_str()),
        (None, "Nothing adds up.")
    );
    w.drop().await;
}

#[tokio::test]
async fn r4_demo_mode_answers_as_in_chat() {
    let w = World::new().await;
    let statement = w.mixed().await;
    let outcome = w
        .reconcile(&DemoProvider, w.owner, (w.org, R::Owner), statement)
        .await
        .unwrap();
    assert_eq!(
        (outcome.mode, outcome.reply.as_str()),
        (Mode::Demo, DEMO_TEXT_NL)
    );
    assert_eq!(outcome.proposal, None);
    w.drop().await;
}

#[tokio::test]
async fn e5_nothing_to_do_never_calls_the_provider() {
    let w = World::new().await;
    let statement = w.mixed().await;
    let script = Scripted::new(Vec::new());
    let sql = "UPDATE bank_transactions SET status = 'ignored', decided_by = $2, \
               decided_at = now(), ignore_reason = 'Settled elsewhere' WHERE statement_id = $1 \
               AND position = 2";
    w.execute(sql, statement).await;
    let only_exact = w
        .reconcile(&script, w.owner, (w.org, R::Owner), statement)
        .await;
    assert_eq!(only_exact.unwrap_err(), conflict());
    let sql = "UPDATE bank_transactions SET status = 'ignored', decided_by = $2, \
               decided_at = now(), ignore_reason = 'Private' WHERE statement_id = $1 \
               AND position = 1";
    w.execute(sql, statement).await;
    let done = w
        .reconcile(&script, w.owner, (w.org, R::Owner), statement)
        .await;
    assert_eq!(done.unwrap_err(), conflict());
    let empty = w.statement(w.org, "S-2").await;
    let none = w
        .reconcile(&script, w.owner, (w.org, R::Owner), empty)
        .await;
    assert_eq!(none.unwrap_err(), conflict());
    assert!(script.requests().is_empty());
    let count = w
        .scalar("SELECT to_json(count(*))::text FROM ai_usage")
        .await;
    assert_eq!(count, json!(0));
    w.drop().await;
}

#[tokio::test]
async fn r4_unknown_or_foreign_statements_and_members_are_refused_before_the_provider() {
    let w = World::new().await;
    let statement = w.mixed().await;
    let foreign = w.statement(w.other, "S-9").await;
    let script = Scripted::new(Vec::new());
    let owner = (w.org, R::Owner);
    for id in [Uuid::from_u128(5), foreign] {
        let missing = w.reconcile(&script, w.owner, owner, id).await;
        assert_eq!(missing.unwrap_err(), AppError::NotFound);
    }
    for role in [R::Member, R::ReadOnly] {
        let denied = w
            .reconcile(&script, w.owner, (w.org, role), statement)
            .await;
        assert_eq!(denied.unwrap_err().code(), "permission_denied", "{role:?}");
    }
    let bookkeeper = Scripted::new(vec![end(&["Done."])]);
    let allowed = w
        .reconcile(&bookkeeper, w.owner, (w.org, R::Bookkeeper), statement)
        .await;
    assert_eq!(allowed.unwrap().reply, "Done.");
    assert!(script.requests().is_empty());
    w.drop().await;
}

#[test]
fn r3_the_prompt_explains_reconciling_without_bank_data() {
    let context = ai::PromptContext {
        organization: "Fictional Ledger BV".into(),
        date: "2026-03-14".into(),
        locale: Locale::En,
        document: None,
    };
    let text = ai::system_prompt(&context);
    let paragraph = "To reconcile an unmatched bank transaction, first read \
                     bank.list_transactions and receivables.list. Then propose one \
                     payments.record step per allocation, with the booking date as paid_on, \
                     method bank_transfer, and the bank reference as the payment reference. \
                     Follow with one bank.match_transaction step whose payment_ids are step \
                     references such as {\"$step\": 0, \"$pointer\": \"/id\"}. Propose \
                     bank.ignore_transaction only with a concrete reason. Never guess when the \
                     amounts do not add up; say so in the reply instead.";
    assert!(
        text.contains(&format!("sentences.\n\n{paragraph}\n")),
        "{text}"
    );
    assert!(text.ends_with(&format!("{paragraph}\n")), "{text}");
    for secret in SECRETS.iter().chain([&ACCOUNT]) {
        assert!(!text.contains(secret), "{secret}");
    }
}
