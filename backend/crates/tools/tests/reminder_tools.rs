#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{AddLine, CreateDocument, HeaderInput, LineInput, LineVat};
use invoicing::IssueInvoice;
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, Permission, TenantId, UserId};
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use payments::RecordPayment;
use proposals::{
    CreateProposal, ProposalStepInput, ToolAutonomyInput, UpdateAutonomy, apply_proposal, settle,
};
use reminders::prepare_due;
use serde_json::{Value, json};
use sqlx::types::Uuid;
use tools::{Effect, dispatch, registry, tool};

fn s(value: &str) -> Option<String> {
    Some(value.to_string())
}

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
    invoice: Uuid,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Alpha', 'alpha') RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) \
                   VALUES ('owner@example.com', 'Owner') RETURNING id";
        let user: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name, email, payment_term_days) \
                   VALUES ($1, 'company', 'Fictional Buyer BV', 'buyer@example.com', 0) \
                   RETURNING id";
        let client: Uuid = sqlx::query_scalar(sql)
            .bind(org)
            .fetch_one(pool)
            .await
            .unwrap();
        let mut world = World {
            test_db,
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
            invoice: Uuid::nil(),
        };
        world.invoice = world.issue(client).await;
        world
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    fn actor(&self, kind: ActorKind) -> Actor {
        Actor {
            user_id: self.user,
            kind,
        }
    }

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        let human = self.actor(ActorKind::Human);
        execute(self.db(), human, self.org, R::Owner, cmd).await
    }

    async fn issue(&self, client: Uuid) -> Uuid {
        let version = get_profile(self.db(), self.org).await.unwrap().version;
        let profile = ProfileInput {
            legal_name: s("Fictional Seller BV"),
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
        };
        let update = UpdateProfile {
            expected_version: version,
            profile,
        };
        self.run(update).await.unwrap();
        let header = HeaderInput {
            client_id: client,
            locale: None,
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
        };
        let create = CreateDocument {
            kind: "invoice".into(),
            header,
        };
        let document = self.run(create).await.unwrap();
        let line = LineInput {
            description: "Fictional design".into(),
            quantity: "1".into(),
            unit: "hour".into(),
            unit_price: "80.00".into(),
            vat: LineVat {
                category: "S".into(),
                basis_points: 2100,
            },
            kind: None,
            optional: None,
            tiers: None,
        };
        let add = AddLine {
            id: document.id,
            expected_version: document.version,
            line,
            position: None,
        };
        let document = self.run(add).await.unwrap();
        let issue = IssueInvoice {
            id: document.id,
            expected_version: document.version,
            issue_date: Some(self.days_ago(9).await),
        };
        self.run(issue).await.unwrap().id
    }

    async fn days_ago(&self, days: i32) -> String {
        let sql = "SELECT to_char((now() AT TIME ZONE 'Europe/Amsterdam')::date - $1, \
                   'YYYY-MM-DD')";
        let query = sqlx::query_scalar(sql).bind(days);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn prepare(&self) -> Uuid {
        prepare_due(self.db(), self.org).await.unwrap().prepared[0]
    }

    async fn call(&self, role: R, name: &str, input: Value) -> AppResult<Value> {
        let ai = self.actor(ActorKind::Ai);
        dispatch(self.db(), ai, self.org, role, name, input).await
    }

    async fn propose(&self, tool: &str, input: Value) -> AppResult<String> {
        let create = CreateProposal {
            summary: "Handle the reminder".into(),
            steps: vec![ProposalStepInput {
                tool: tool.into(),
                input,
            }],
            ..Default::default()
        };
        let proposal = self.run(create).await.unwrap();
        let settled = settle(self.db(), self.user, self.org, R::Owner, proposal.id).await;
        let settled = settled.unwrap();
        assert_eq!(settled.approval, "pending_review");
        let applied = apply_proposal(
            self.db(),
            self.user,
            self.org,
            R::Owner,
            proposal.id,
            settled.version,
        );
        Ok(applied.await?.status)
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn spec(name: &str) -> (Effect, Permission, bool, Value) {
    let found = tool(name).unwrap();
    let required = found.input_schema["required"].clone();
    (found.effect, found.permission, found.auto_allowed, required)
}

#[test]
fn r7_the_reminder_tools_are_registered_last() {
    let names: Vec<&str> = registry()
        .iter()
        .map(|spec| spec.name)
        .filter(|name| name.starts_with("reminders."))
        .collect();
    assert_eq!(
        names,
        ["reminders.list", "reminders.send", "reminders.dismiss"]
    );
    let list = (Effect::Read, Permission::DocumentsRead, false, Value::Null);
    assert_eq!(spec("reminders.list"), list);
    let status = &tool("reminders.list").unwrap().input_schema["properties"]["status"];
    assert!(status.is_object());
    let required = json!(["reminder_id"]);
    let write = (Effect::Write, Permission::InvoicesIssue, false, required);
    assert_eq!(spec("reminders.send"), write);
    assert_eq!(spec("reminders.dismiss"), write);
    let id = &tool("reminders.send").unwrap().input_schema["properties"]["reminder_id"];
    assert_eq!(id["format"], "uuid");
}

#[tokio::test]
async fn r7_reminder_writes_always_need_an_approval() {
    let w = World::new().await;
    for tool in ["reminders.send", "reminders.dismiss"] {
        let autonomous = ToolAutonomyInput {
            tool: tool.into(),
            level: "autonomous".into(),
            max_amount: None,
            max_amount_per_day: None,
        };
        let everything = UpdateAutonomy {
            expected_version: 0,
            deadline_days: 3,
            tools: vec![autonomous],
        };
        let refused = w.run(everything).await.unwrap_err();
        let kernel::AppError::Validation { fields } = refused else {
            unreachable!("{refused:?}")
        };
        let codes: Vec<(&str, &str)> = fields
            .iter()
            .map(|f| (f.field.as_str(), f.code.as_str()))
            .collect();
        assert_eq!(codes, [("tools[0].level", "approval_required")]);
    }
    w.drop().await;
}

#[tokio::test]
async fn r7_list_send_and_dismiss_through_the_tools() {
    let w = World::new().await;
    let id = w.prepare().await;
    let listed = w
        .call(R::ReadOnly, "reminders.list", json!({}))
        .await
        .unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["id"], json!(id));
    assert_eq!(listed[0]["status"], "pending");
    assert_eq!(listed[0]["outstanding"], "96.80");
    let filtered = json!({ "status": "sent" });
    let none = w.call(R::ReadOnly, "reminders.list", filtered).await;
    assert_eq!(none.unwrap(), json!([]));
    let input = json!({ "reminder_id": id });
    let denied = w.call(R::ReadOnly, "reminders.send", input.clone()).await;
    assert_eq!(denied.unwrap_err().code(), "permission_denied");
    let sent = w.call(R::Owner, "reminders.send", input.clone()).await;
    let sent = sent.unwrap();
    assert_eq!(sent["reminder"]["status"], "sent");
    assert_eq!(sent["mail"]["to"], json!(["buyer@example.com"]));
    assert_eq!(sent["mail"]["ai_drafted"], true);
    let again = w.call(R::Owner, "reminders.dismiss", input).await;
    assert_eq!(again.unwrap_err().code(), "reminder_not_pending");
    w.drop().await;
}

#[tokio::test]
async fn r7_send_and_dismiss_apply_as_proposals() {
    let w = World::new().await;
    let id = w.prepare().await;
    let input = json!({ "reminder_id": id });
    assert_eq!(
        w.propose("reminders.dismiss", input).await.unwrap(),
        "applied"
    );
    let listed = w.call(R::Owner, "reminders.list", json!({})).await.unwrap();
    assert_eq!(listed[0]["status"], "dismissed");
    let sql = "UPDATE reminder_policies SET level2_days = 9";
    sqlx::query(sql).execute(w.db().pool()).await.unwrap();
    let next = w.prepare().await;
    let input = json!({ "reminder_id": next });
    assert_eq!(w.propose("reminders.send", input).await.unwrap(), "applied");
    let listed = w.call(R::Owner, "reminders.list", json!({})).await.unwrap();
    assert_eq!(listed[0]["status"], "sent");
    assert_eq!(listed[0]["level"], 2);
    let sql = "SELECT count(*) FROM audit_log WHERE command = 'reminders.send' \
               AND proposal_id IS NOT NULL";
    let trail: i64 = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(trail, 1);
    w.drop().await;
}

#[tokio::test]
async fn r7_a_proposal_to_send_an_obsolete_reminder_fails() {
    let w = World::new().await;
    let id = w.prepare().await;
    let payment = RecordPayment {
        document_id: w.invoice,
        amount: "96.80".into(),
        paid_on: w.days_ago(0).await,
        method: "bank_transfer".into(),
        reference: None,
        note: None,
    };
    w.run(payment).await.unwrap();
    let input = json!({ "reminder_id": id });
    assert_eq!(w.propose("reminders.send", input).await.unwrap(), "failed");
    let listed = w.call(R::Owner, "reminders.list", json!({})).await.unwrap();
    assert_eq!(listed[0]["status"], "pending");
    w.drop().await;
}
