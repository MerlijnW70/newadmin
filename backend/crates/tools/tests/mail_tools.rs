#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{AddLine, CreateDocument, HeaderInput, LineInput, LineVat};
use invoicing::IssueInvoice;
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, Permission, TenantId, UserId};
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use proposals::{
    CreateProposal, ProposalStepInput, ToolAutonomyInput, UpdateAutonomy, apply_proposal, settle,
};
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
        let sql = "INSERT INTO clients (organization_id, kind, name, coc_number) \
                   VALUES ($1, 'company', 'Fictional Buyer BV', '87654321') RETURNING id";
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

    fn human(&self) -> Actor {
        Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        }
    }

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        execute(self.db(), self.human(), self.org, R::Owner, cmd).await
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
            issue_date: s("2026-03-02"),
        };
        self.run(issue).await.unwrap().id
    }

    async fn call(&self, role: R, name: &str) -> AppResult<Value> {
        let ai = Actor {
            user_id: self.user,
            kind: ActorKind::Ai,
        };
        let input = json!({ "document_id": self.invoice });
        dispatch(self.db(), ai, self.org, role, name, input).await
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
fn r9_the_mail_tools_are_registered_last_and_never_auto_allowed() {
    let names: Vec<&str> = registry()
        .iter()
        .map(|spec| spec.name)
        .filter(|name| name.starts_with("mail."))
        .collect();
    assert_eq!(names, ["mail.send_document", "mail.messages"]);
    let required = json!([
        "document_id",
        "to",
        "subject",
        "body",
        "attach_pdf",
        "attach_ubl"
    ]);
    let send = (Effect::Write, Permission::InvoicesIssue, false, required);
    assert_eq!(spec("mail.send_document"), send);
    let read = (
        Effect::Read,
        Permission::DocumentsRead,
        false,
        json!(["document_id"]),
    );
    assert_eq!(spec("mail.messages"), read);
    let schema = &tool("mail.messages").unwrap().input_schema;
    assert_eq!(schema["properties"]["document_id"]["format"], "uuid");
    let send = &tool("mail.send_document").unwrap().input_schema;
    assert_eq!(send["properties"]["cc"]["type"], "array");
}

#[tokio::test]
async fn r9_mail_send_is_always_a_proposal_and_marks_the_mail_ai_drafted() {
    let w = World::new().await;
    let autonomous = ToolAutonomyInput {
        tool: "mail.send_document".into(),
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
    let input = json!({
        "document_id": w.invoice,
        "to": ["buyer@example.com"],
        "subject": "Factuur",
        "body": "Beste klant,\n\nZie de bijlage.",
        "attach_pdf": true,
        "attach_ubl": false,
    });
    let create = CreateProposal {
        summary: "Mail the invoice".into(),
        steps: vec![ProposalStepInput {
            tool: "mail.send_document".into(),
            input: input.clone(),
        }],
        ..Default::default()
    };
    let proposal = w.run(create).await.unwrap();
    let settled = settle(w.db(), w.user, w.org, R::Owner, proposal.id).await;
    let settled = settled.unwrap();
    assert_eq!(
        (settled.status.as_str(), settled.approval.as_str()),
        ("pending", "pending_review")
    );
    let none = w.call(R::ReadOnly, "mail.messages").await.unwrap();
    assert_eq!(none, json!([]));
    let applied = apply_proposal(
        w.db(),
        w.user,
        w.org,
        R::Owner,
        proposal.id,
        settled.version,
    );
    assert_eq!(applied.await.unwrap().status, "applied");
    let listed = w.call(R::ReadOnly, "mail.messages").await.unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["document_id"], json!(w.invoice));
    assert_eq!(listed[0]["status"], "queued");
    assert_eq!(listed[0]["ai_drafted"], true);
    assert!(listed[0].get("body").is_none());
    let sql = "SELECT body FROM mail_messages";
    let body: String = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    let disclosure = mail::templates::DISCLOSURE_NL;
    assert_eq!(
        body,
        format!("Beste klant,\n\nZie de bijlage.\n\n{disclosure}")
    );
    let sql = "SELECT proposal_id FROM audit_log WHERE command = 'mail.send_document'";
    let query = sqlx::query_scalar::<_, Option<Uuid>>(sql);
    let trail = query.fetch_one(w.db().pool()).await.unwrap();
    assert_eq!(trail, Some(proposal.id));
    let ai = Actor {
        user_id: w.user,
        kind: ActorKind::Ai,
    };
    let denied = dispatch(w.db(), ai, w.org, R::ReadOnly, "mail.send_document", input);
    assert_eq!(denied.await.unwrap_err().code(), "permission_denied");
    w.drop().await;
}
