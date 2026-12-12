#![cfg(test)]

use commands::{
    Batch, Command, CommandCtx, SubjectType, TrailEntry, after_state, execute, export_trail,
    subject_trail,
};
use db::FINALIZED_IMMUTABLE;
use db::{Db, DbError, TestDb};
use kernel::{
    Actor, ActorKind, AppError, AppResult, Code, MembershipRole, Permission, TenantId, UserId,
};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::types::Uuid;

const PROBE_CONFLICT: Code = Code::new("probe_conflict");

#[derive(Serialize)]
struct Touch {
    subject: Uuid,
    kind: SubjectType,
}

#[derive(Debug, Serialize)]
struct Touched {
    id: Uuid,
    kind: SubjectType,
    note: &'static str,
}

impl Command for Touch {
    const NAME: &'static str = "probe.touch";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = Touched;

    fn audit_output(output: &Touched) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Touched) -> Option<(SubjectType, Uuid)> {
        Some((output.kind, output.id))
    }

    async fn run(self, _ctx: &mut CommandCtx<'_>) -> AppResult<Touched> {
        Ok(Touched {
            id: self.subject,
            kind: self.kind,
            note: "after",
        })
    }
}

#[derive(Serialize)]
struct Plain;

impl Command for Plain {
    const NAME: &'static str = "probe.plain";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = ();

    async fn run(self, _ctx: &mut CommandCtx<'_>) -> AppResult<()> {
        Ok(())
    }
}

#[derive(Serialize)]
struct Raise {
    message: String,
}

impl Command for Raise {
    const NAME: &'static str = "probe.raise";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = ();

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<()> {
        let sql = "SELECT raise_probe($1)";
        sqlx::query(sql)
            .bind(&self.message)
            .execute(ctx.conn())
            .await
            .map_err(DbError::from)?;
        Ok(())
    }
}

type Stamp = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<Uuid>,
    Option<Uuid>,
    Option<String>,
);

struct World {
    test_db: TestDb,
    tenant: TenantId,
    other: TenantId,
    user: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
        let mut tenants = Vec::new();
        for slug in ["fictional", "elsewhere"] {
            let id = sqlx::query_scalar(sql).bind(slug).fetch_one(pool).await;
            tenants.push(TenantId::from_uuid(id.unwrap()));
        }
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@example.test', 'Ann') \
                   RETURNING id";
        let user = UserId::from_uuid(sqlx::query_scalar(sql).fetch_one(pool).await.unwrap());
        let mut tx = test_db.db().system_tx().await.unwrap();
        sqlx::raw_sql(
            "CREATE FUNCTION raise_probe(message text) RETURNS void LANGUAGE plpgsql AS \
             $$ BEGIN RAISE EXCEPTION '%', message USING ERRCODE = 'P0001'; END $$; \
             GRANT EXECUTE ON FUNCTION raise_probe(text) TO app_tenant;",
        )
        .execute(tx.conn())
        .await
        .unwrap();
        tx.commit().await.unwrap();
        World {
            test_db,
            tenant: tenants[0],
            other: tenants[1],
            user,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    fn actor(&self) -> Actor {
        Actor {
            user_id: self.user,
            kind: ActorKind::Ai,
        }
    }

    async fn run<C: Command>(&self, tenant: TenantId, cmd: C) -> AppResult<C::Output> {
        execute(self.db(), self.actor(), tenant, MembershipRole::Owner, cmd).await
    }

    async fn begin(&self) -> Batch<'_> {
        Batch::begin(self.db(), self.actor(), self.tenant, MembershipRole::Owner)
            .await
            .unwrap()
    }

    async fn stamps(&self) -> Vec<Stamp> {
        let sql = "SELECT command, outcome, error_code, subject_type, subject_id, proposal_id, \
                   ai_model FROM audit_log ORDER BY id";
        sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }

    async fn outputs(&self) -> Vec<Value> {
        let sql = "SELECT input::text FROM audit_log ORDER BY id";
        let rows: Vec<String> = sqlx::query_scalar(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap();
        rows.iter()
            .map(|row| serde_json::from_str(row).unwrap())
            .collect()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn touch(subject: Uuid, kind: SubjectType) -> Touch {
    Touch { subject, kind }
}

fn ids(entries: &[TrailEntry]) -> Vec<i64> {
    entries.iter().map(|entry| entry.entry.id).collect()
}

#[tokio::test]
async fn execute_writes_the_subject_and_the_full_after_state() {
    let w = World::new().await;
    let subject = Uuid::from_u128(11);
    w.run(w.tenant, touch(subject, SubjectType::Document))
        .await
        .unwrap();
    w.run(w.tenant, Plain).await.unwrap();
    let stamps = w.stamps().await;
    let touched = (
        "probe.touch".to_string(),
        "ok".to_string(),
        None,
        Some("document".to_string()),
        Some(subject),
        None,
        None,
    );
    let plain = (
        "probe.plain".to_string(),
        "ok".to_string(),
        None,
        None,
        None,
        None,
        None,
    );
    assert_eq!(stamps, [touched, plain]);
    let output = json!({ "id": subject, "kind": "document", "note": "after" });
    let input = json!({ "subject": subject, "kind": "document" });
    assert_eq!(
        w.outputs().await[0],
        json!({ "input": input, "output": output })
    );
    w.drop().await;
}

#[tokio::test]
async fn batch_writes_subjects_and_with_trail_stamps_ok_and_failure_rows() {
    let w = World::new().await;
    let (client, payment) = (Uuid::from_u128(21), Uuid::from_u128(22));
    let mut batch = w.begin().await;
    batch.run(touch(client, SubjectType::Client)).await.unwrap();
    batch.commit().await.unwrap();
    let proposal = Uuid::from_u128(23);
    let mut batch = w
        .begin()
        .await
        .with_trail(proposal, Some("fictional-model".into()));
    batch
        .run(touch(payment, SubjectType::Payment))
        .await
        .unwrap();
    batch.commit().await.unwrap();
    let batch = w.begin().await.with_trail(proposal, None);
    let error = AppError::Conflict {
        code: PROBE_CONFLICT,
        message: "Probe failed".into(),
    };
    batch.fail("probe.touch", &json!({}), &error).await;
    let stamps = w.stamps().await;
    let model = Some("fictional-model".to_string());
    assert_eq!(
        stamps,
        [
            (
                "probe.touch".into(),
                "ok".into(),
                None,
                Some("client".into()),
                Some(client),
                None,
                None
            ),
            (
                "probe.touch".into(),
                "ok".into(),
                None,
                Some("payment".into()),
                Some(payment),
                Some(proposal),
                model
            ),
            (
                "probe.touch".into(),
                "error".into(),
                Some("probe_conflict".into()),
                None,
                None,
                Some(proposal),
                None
            ),
        ]
    );
    w.drop().await;
}

#[tokio::test]
async fn subject_trail_is_oldest_first_and_only_that_subject() {
    let w = World::new().await;
    let (first, second) = (Uuid::from_u128(31), Uuid::from_u128(32));
    for subject in [first, second, first, first] {
        w.run(w.tenant, touch(subject, SubjectType::Proposal))
            .await
            .unwrap();
    }
    w.run(w.tenant, touch(first, SubjectType::Client))
        .await
        .unwrap();
    w.run(w.other, touch(first, SubjectType::Proposal))
        .await
        .unwrap();
    let trail = subject_trail(w.db(), w.tenant, SubjectType::Proposal, first)
        .await
        .unwrap();
    assert_eq!(trail.len(), 3);
    let found = ids(&trail);
    let mut sorted = found.clone();
    sorted.sort_unstable();
    assert_eq!(found, sorted);
    for entry in &trail {
        assert_eq!(entry.subject_type, Some(SubjectType::Proposal));
        assert_eq!(entry.subject_id, Some(first));
        assert_eq!(entry.entry.actor_kind, "ai");
        assert_eq!(entry.entry.input["output"]["id"], json!(first));
    }
    let none = subject_trail(w.db(), w.tenant, SubjectType::Payment, first).await;
    assert_eq!(none.unwrap(), []);
    w.drop().await;
}

#[tokio::test]
async fn export_trail_pages_by_ascending_id_within_the_tenant() {
    let w = World::new().await;
    for index in 0..5 {
        w.run(w.tenant, touch(Uuid::from_u128(index), SubjectType::Client))
            .await
            .unwrap();
    }
    w.run(w.other, Plain).await.unwrap();
    let first = export_trail(w.db(), w.tenant, None, Some(2)).await.unwrap();
    assert_eq!(first.entries.len(), 2);
    assert_eq!(first.next_after_id, Some(first.entries[1].entry.id));
    let second = export_trail(w.db(), w.tenant, first.next_after_id, Some(2))
        .await
        .unwrap();
    let third = export_trail(w.db(), w.tenant, second.next_after_id, Some(2))
        .await
        .unwrap();
    assert_eq!(third.entries.len(), 1);
    assert_eq!(third.next_after_id, None);
    let paged: Vec<i64> = [&first, &second, &third]
        .iter()
        .flat_map(|page| ids(&page.entries))
        .collect();
    let all = export_trail(w.db(), w.tenant, None, None).await.unwrap();
    assert_eq!(ids(&all.entries), paged);
    assert_eq!(all.next_after_id, None);
    assert!(paged.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(all.entries.iter().all(|e| e.entry.command == "probe.touch"));
    let exact = export_trail(w.db(), w.tenant, None, Some(5)).await.unwrap();
    assert_eq!(exact.next_after_id, Some(paged[4]));
    let past = export_trail(w.db(), w.tenant, Some(paged[4]), None).await;
    assert_eq!(past.unwrap().entries, []);
    let clamped = export_trail(w.db(), w.tenant, None, Some(0)).await.unwrap();
    assert_eq!(ids(&clamped.entries), [paged[0]]);
    w.drop().await;
}

#[tokio::test]
async fn immutable_raises_become_finalized_immutable_conflicts() {
    let w = World::new().await;
    let refused = Raise {
        message: "immutable: probe is finalized".into(),
    };
    let error = w.run(w.tenant, refused).await.unwrap_err();
    assert_eq!(
        error,
        AppError::Conflict {
            code: FINALIZED_IMMUTABLE,
            message: "A finalized record cannot be changed".into(),
        }
    );
    assert_eq!(error.status_code(), 409);
    let other = Raise {
        message: "something else".into(),
    };
    let error = w.run(w.tenant, other).await.unwrap_err();
    assert!(matches!(error, AppError::Internal(_)), "{error:?}");
    let codes: Vec<Option<String>> = w.stamps().await.into_iter().map(|s| s.2).collect();
    assert_eq!(
        codes,
        [Some("finalized_immutable".into()), Some("internal".into())]
    );
    w.drop().await;
}

#[tokio::test]
async fn bank_statements_and_transactions_are_trail_subjects() {
    let w = World::new().await;
    let (statement, transaction) = (Uuid::from_u128(41), Uuid::from_u128(42));
    w.run(w.tenant, touch(statement, SubjectType::BankStatement))
        .await
        .unwrap();
    w.run(w.tenant, touch(transaction, SubjectType::BankTransaction))
        .await
        .unwrap();
    let subjects: Vec<(Option<String>, Option<Uuid>)> = w
        .stamps()
        .await
        .into_iter()
        .map(|stamp| (stamp.3, stamp.4))
        .collect();
    assert_eq!(
        subjects,
        [
            (Some("bank_statement".into()), Some(statement)),
            (Some("bank_transaction".into()), Some(transaction)),
        ]
    );
    let trail = subject_trail(w.db(), w.tenant, SubjectType::BankTransaction, transaction)
        .await
        .unwrap();
    assert_eq!(trail.len(), 1);
    assert_eq!(trail[0].subject_type, Some(SubjectType::BankTransaction));
    let none = subject_trail(w.db(), w.tenant, SubjectType::BankStatement, transaction).await;
    assert_eq!(none.unwrap(), []);
    w.drop().await;
}
