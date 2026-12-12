#![cfg(test)]

use db::{Db, TestDb};
use kernel::{AppError, TenantId};
use proposals::metrics::{corrections_basis, range_invalid};
use proposals::{AiMetrics, MetricCounts, RANGE_INVALID, ai_metrics};
use serde_json::{Value, json};
use sqlx::types::Uuid;

const DAY: &str = "2026-03-10 12:00:00+00";
const FROM: Option<&str> = Some("2026-03-01");
const TO: Option<&str> = Some("2026-04-01");

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    user: Uuid,
}

struct Fixture<'a> {
    origin: &'a str,
    model: Option<&'a str>,
    status: &'a str,
    approval: &'a str,
    edits: i32,
    at: &'a str,
    tools: &'a [&'a str],
}

const BASE: Fixture<'static> = Fixture {
    origin: "chat",
    model: Some("model-a"),
    status: "pending",
    approval: "pending_review",
    edits: 0,
    at: DAY,
    tools: &["clients.create"],
};

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let mut orgs = Vec::new();
        for slug in ["alpha", "beta"] {
            let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
            let id = sqlx::query_scalar(sql).bind(slug).fetch_one(pool).await;
            orgs.push(TenantId::from_uuid(id.unwrap()));
        }
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@x.test', 'A') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            test_db,
            org: orgs[0],
            other: orgs[1],
            user,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn insert(&self, org: TenantId, f: &Fixture<'_>) -> Uuid {
        let sql = "INSERT INTO ai_proposals (organization_id, created_by, summary, status, \
                   approval, policy_version, decided_by, decided_at, due_at, origin, model, \
                   human_edits, created_at) VALUES ($1, $2, 'S', $3, $4, \
                   CASE WHEN $4 = 'auto_approved' THEN 1 END, \
                   CASE WHEN $4 = 'human_approved' THEN $2 END, \
                   CASE WHEN $3 IN ('applied', 'rejected') \
                   THEN $5::timestamptz + interval '1 hour' END, \
                   $5::timestamptz + interval '3 days', $6, $7, $8, $5::timestamptz) RETURNING id";
        let query = sqlx::query_scalar(sql)
            .bind(org.as_uuid())
            .bind(self.user)
            .bind(f.status)
            .bind(f.approval)
            .bind(f.at)
            .bind(f.origin)
            .bind(f.model)
            .bind(f.edits);
        let id: Uuid = query.fetch_one(self.db().pool()).await.unwrap();
        for (position, tool) in f.tools.iter().enumerate().rev() {
            let sql = "INSERT INTO ai_proposal_steps (proposal_id, organization_id, position, \
                       tool, input) VALUES ($1, $2, $3, $4, '{}')";
            let query = sqlx::query(sql)
                .bind(id)
                .bind(org.as_uuid())
                .bind(i32::try_from(position).unwrap())
                .bind(*tool);
            query.execute(self.db().pool()).await.unwrap();
        }
        id
    }

    async fn add(&self, f: &Fixture<'_>) -> Uuid {
        self.insert(self.org, f).await
    }

    async fn audit(&self, command: &str, subject: Uuid, proposal: Option<Uuid>, at: &str) {
        self.audit_input(command, subject, proposal, at, json!({}))
            .await;
    }

    async fn audit_input(
        &self,
        command: &str,
        subject: Uuid,
        proposal: Option<Uuid>,
        at: &str,
        input: Value,
    ) {
        let sql = "INSERT INTO audit_log (organization_id, actor_kind, command, outcome, input, \
                   created_at, subject_type, subject_id, proposal_id) \
                   VALUES ($1, 'ai', $2, 'ok', $3, $4::timestamptz, 'payment', $5, $6)";
        let query = sqlx::query(sql)
            .bind(self.org.as_uuid())
            .bind(command)
            .bind(input)
            .bind(at)
            .bind(subject)
            .bind(proposal);
        query.execute(self.db().pool()).await.unwrap();
    }

    async fn metrics(&self, from: Option<&str>, to: Option<&str>) -> AiMetrics {
        ai_metrics(self.db(), self.org, from, to).await.unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn counts(values: [i64; 9], rate: Option<&str>) -> MetricCounts {
    MetricCounts {
        created: values[0],
        pending: values[1],
        rejected: values[2],
        failed: values[3],
        applied: values[4],
        auto_applied: values[5],
        approved_unedited: values[6],
        approved_edited: values[7],
        corrections: values[8],
        unedited_rate: rate.map(String::from),
    }
}

fn keys(metrics: &AiMetrics) -> Vec<(&str, &str, &str, i64)> {
    let groups = metrics.groups.iter();
    let found = groups.map(|g| {
        (
            g.origin.as_str(),
            g.tool.as_str(),
            g.model.as_str(),
            g.counts.created,
        )
    });
    found.collect()
}

fn range_error(result: Result<AiMetrics, AppError>) {
    let error = result.err();
    assert_eq!(error, Some(range_invalid()));
    let Some(AppError::BadRequest { code, .. }) = error else {
        unreachable!()
    };
    assert_eq!(code, RANGE_INVALID);
}

#[tokio::test]
async fn r3_every_bucket_is_counted() {
    let w = World::new().await;
    let applied = |approval, edits| Fixture {
        status: "applied",
        approval,
        edits,
        ..BASE
    };
    w.add(&BASE).await;
    w.add(&Fixture {
        status: "rejected",
        ..BASE
    })
    .await;
    w.add(&Fixture {
        status: "rejected",
        ..BASE
    })
    .await;
    w.add(&Fixture {
        status: "failed",
        ..BASE
    })
    .await;
    w.add(&applied("auto_approved", 0)).await;
    w.add(&applied("human_approved", 0)).await;
    w.add(&applied("human_approved", 0)).await;
    w.add(&applied("human_approved", 1)).await;
    w.add(&applied("human_approved", 3)).await;
    let metrics = w.metrics(FROM, TO).await;
    let expected = counts([9, 1, 2, 1, 5, 1, 2, 2, 0], Some("0.4286"));
    assert_eq!(metrics.groups.len(), 1);
    assert_eq!(metrics.groups[0].counts, expected);
    assert_eq!(metrics.totals, expected);
    w.drop().await;
}

#[tokio::test]
async fn r3_groups_by_origin_first_tool_and_model() {
    let w = World::new().await;
    let two = &["documents.create", "clients.create"];
    w.add(&BASE).await;
    w.add(&BASE).await;
    w.add(&Fixture {
        origin: "api",
        ..BASE
    })
    .await;
    w.add(&Fixture {
        model: None,
        ..BASE
    })
    .await;
    w.add(&Fixture { tools: two, ..BASE }).await;
    w.add(&Fixture { tools: &[], ..BASE }).await;
    w.add(&Fixture {
        model: Some("model-b"),
        ..BASE
    })
    .await;
    let metrics = w.metrics(FROM, TO).await;
    let expected = [
        ("api", "clients.create", "model-a", 1),
        ("chat", "clients.create", "model-a", 2),
        ("chat", "clients.create", "model-b", 1),
        ("chat", "clients.create", "none", 1),
        ("chat", "documents.create", "model-a", 1),
        ("chat", "none", "model-a", 1),
    ];
    assert_eq!(keys(&metrics), expected);
    assert_eq!(metrics.totals.created, 7);
    w.drop().await;
}

#[tokio::test]
async fn r3_the_range_starts_and_ends_at_amsterdam_midnight() {
    let w = World::new().await;
    let at = |at| Fixture { at, ..BASE };
    w.add(&at("2026-02-28 22:59:59.999999+00")).await;
    w.add(&at("2026-02-28 23:00:00+00")).await;
    w.add(&at("2026-03-31 21:59:59.999999+00")).await;
    w.add(&at("2026-03-31 22:00:00+00")).await;
    let metrics = w.metrics(FROM, TO).await;
    assert_eq!(
        (metrics.from.as_str(), metrics.to.as_str()),
        ("2026-03-01", "2026-04-01")
    );
    assert_eq!(metrics.totals.created, 2);
    let first_day = w.metrics(Some("2026-02-28"), Some("2026-03-01")).await;
    assert_eq!(first_day.totals.created, 1);
    let empty = w.metrics(Some("2026-03-01"), Some("2026-03-01")).await;
    assert!(empty.groups.is_empty());
    assert_eq!(empty.totals, counts([0; 9], None));
    let longest = w.metrics(Some("2025-04-01"), Some("2026-04-02")).await;
    assert_eq!(longest.totals.created, 4);
    range_error(ai_metrics(w.db(), w.org, Some("2025-04-01"), Some("2026-04-03")).await);
    range_error(ai_metrics(w.db(), w.org, Some("2026-03-02"), Some("2026-03-01")).await);
    range_error(ai_metrics(w.db(), w.org, Some("2026-02-30"), TO).await);
    range_error(ai_metrics(w.db(), w.org, FROM, Some("today")).await);
    w.drop().await;
}

#[tokio::test]
async fn r4_the_defaults_are_the_last_thirty_days_in_amsterdam() {
    let w = World::new().await;
    let sql = "SELECT to_char(d - 29, 'YYYY-MM-DD'), to_char(d + 1, 'YYYY-MM-DD') \
               FROM (SELECT (now() AT TIME ZONE 'Europe/Amsterdam')::date AS d) t";
    let (from, to): (String, String) = sqlx::query_as(sql).fetch_one(w.db().pool()).await.unwrap();
    let metrics = w.metrics(None, None).await;
    assert_eq!(
        (metrics.from.as_str(), metrics.to.as_str()),
        (from.as_str(), to.as_str())
    );
    let only_to = w.metrics(None, Some("2026-03-31")).await;
    assert_eq!(only_to.from, "2026-03-01");
    let only_from = w.metrics(Some(&from), None).await;
    assert_eq!(only_from.to, to);
    w.drop().await;
}

#[tokio::test]
async fn r3_other_tenants_are_not_counted() {
    let w = World::new().await;
    w.add(&BASE).await;
    w.insert(w.other, &BASE).await;
    w.insert(
        w.other,
        &Fixture {
            origin: "mcp",
            ..BASE
        },
    )
    .await;
    let metrics = w.metrics(FROM, TO).await;
    assert_eq!(keys(&metrics), [("chat", "clients.create", "model-a", 1)]);
    let other = ai_metrics(w.db(), w.other, FROM, TO).await.unwrap();
    assert_eq!(other.totals.created, 2);
    w.drop().await;
}

#[tokio::test]
async fn r3_a_reversal_counts_within_thirty_days_and_not_after() {
    let w = World::new().await;
    let applied = Fixture {
        status: "applied",
        approval: "human_approved",
        tools: &["payments.record"],
        ..BASE
    };
    let ids = [
        w.add(&applied).await,
        w.add(&applied).await,
        w.add(&applied).await,
    ];
    let at = "2026-03-10 13:00:00+00";
    let (inside, outside, other) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    w.audit("payments.record", inside, Some(ids[0]), at).await;
    w.audit("payments.void", inside, None, "2026-04-09 13:00:00+00")
        .await;
    w.audit("payments.record", outside, Some(ids[1]), at).await;
    w.audit(
        "payments.void",
        outside,
        None,
        "2026-04-09 13:00:00.000001+00",
    )
    .await;
    w.audit("payments.record", other, Some(ids[2]), at).await;
    w.audit(
        "payments.void",
        Uuid::new_v4(),
        None,
        "2026-03-11 13:00:00+00",
    )
    .await;
    w.audit(
        "bank.reopen_transaction",
        other,
        None,
        "2026-03-11 13:00:00+00",
    )
    .await;
    let metrics = w.metrics(FROM, TO).await;
    assert_eq!(metrics.totals.corrections, 1);
    assert_eq!(metrics.groups[0].counts.corrections, 1);
    w.drop().await;
}

#[tokio::test]
async fn r3_bank_and_credit_reversals_match_their_subject() {
    let w = World::new().await;
    let applied = |tools| Fixture {
        status: "applied",
        approval: "auto_approved",
        tools,
        ..BASE
    };
    let bank = w.add(&applied(&["bank.match_transaction"])).await;
    let issue = w.add(&applied(&["documents.issue"])).await;
    let at = "2026-03-10 13:00:00+00";
    let later = "2026-03-20 13:00:00+00";
    let (transaction, invoice, note) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    w.audit("bank.match_transaction", transaction, Some(bank), at)
        .await;
    w.audit("bank.reopen_transaction", transaction, None, later)
        .await;
    w.audit("documents.issue", invoice, Some(issue), at).await;
    let credit = json!({ "input": { "id": invoice, "expected_version": 2 } });
    w.audit_input("documents.credit_invoice", note, None, later, credit)
        .await;
    w.audit("documents.credit_invoice", invoice, None, later)
        .await;
    let metrics = w.metrics(FROM, TO).await;
    let found: Vec<(&str, i64)> = metrics
        .groups
        .iter()
        .map(|g| (g.tool.as_str(), g.counts.corrections))
        .collect();
    assert_eq!(
        found,
        [("bank.match_transaction", 1), ("documents.issue", 1)]
    );
    assert_eq!(metrics.totals.corrections, 2);
    w.drop().await;
}

#[tokio::test]
async fn r1_edits_are_counted_since_the_first_tracked_proposal() {
    let w = World::new().await;
    let metrics = w.metrics(FROM, TO).await;
    assert_eq!(metrics.edits_counted_since, None);
    assert_eq!(metrics.correction_days, 30);
    assert_eq!(metrics.corrections_basis, corrections_basis());
    let legacy = w
        .add(&Fixture {
            at: "2026-01-01 08:00:00+00",
            ..BASE
        })
        .await;
    let sql = "UPDATE ai_proposals SET edits_tracked = false WHERE id = $1";
    sqlx::query(sql)
        .bind(legacy)
        .execute(w.db().pool())
        .await
        .unwrap();
    w.insert(
        w.other,
        &Fixture {
            at: "2026-01-02 08:00:00+00",
            ..BASE
        },
    )
    .await;
    w.add(&Fixture {
        at: "2026-02-03 04:05:06.789+00",
        ..BASE
    })
    .await;
    w.add(&Fixture {
        at: "2026-02-04 08:00:00+00",
        ..BASE
    })
    .await;
    let metrics = w.metrics(FROM, TO).await;
    let since = metrics.edits_counted_since.as_deref();
    assert_eq!(since, Some("2026-02-03T04:05:06.789000Z"));
    w.drop().await;
}

#[tokio::test]
async fn e1_an_edited_then_rejected_proposal_counts_as_rejected() {
    let w = World::new().await;
    w.add(&Fixture {
        status: "rejected",
        edits: 2,
        ..BASE
    })
    .await;
    let metrics = w.metrics(FROM, TO).await;
    assert_eq!(
        metrics.totals,
        counts([1, 0, 1, 0, 0, 0, 0, 0, 0], Some("0.0000"))
    );
    w.drop().await;
}

#[tokio::test]
async fn e2_an_extraction_counts_under_its_origin_tool_and_model() {
    let w = World::new().await;
    let extraction = Fixture {
        origin: "extraction",
        model: Some("reader-1"),
        status: "applied",
        approval: "human_approved",
        tools: &["inbox.record_fields"],
        ..BASE
    };
    let id = w.add(&extraction).await;
    let subject = Uuid::new_v4();
    w.audit(
        "inbox.record_fields",
        subject,
        Some(id),
        "2026-03-10 13:00:00+00",
    )
    .await;
    let metrics = w.metrics(FROM, TO).await;
    assert_eq!(
        keys(&metrics),
        [("extraction", "inbox.record_fields", "reader-1", 1)]
    );
    let expected = counts([1, 0, 0, 0, 1, 0, 1, 0, 0], Some("1.0000"));
    assert_eq!(metrics.groups[0].counts, expected);
    w.drop().await;
}
