#![cfg(test)]

use commands::{Batch, Command, CommandCtx, SubjectType, execute};
use db::{Db, TestDb};
use kernel::{
    Actor, ActorKind, AppError, AppResult, Code, MembershipRole, Permission, TenantId, UserId,
};
use serde::Serialize;
use serde_json::json;
use sqlx::types::Uuid;

const PROBE_CONFLICT: Code = Code::new("probe_conflict");

#[derive(Serialize)]
struct Touch {
    subject: Uuid,
}

impl Command for Touch {
    const NAME: &'static str = "probe.touch";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = Uuid;

    fn audit_subject(output: &Uuid) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Client, *output))
    }

    async fn run(self, _ctx: &mut CommandCtx<'_>) -> AppResult<Uuid> {
        Ok(self.subject)
    }
}

type Stamp = (
    String,
    String,
    Option<Uuid>,
    Option<Uuid>,
    Option<String>,
    Option<Uuid>,
);

struct World {
    test_db: TestDb,
    tenant: TenantId,
    user: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Fictional', 'fictional') \
                   RETURNING id";
        let tenant = TenantId::from_uuid(sqlx::query_scalar(sql).fetch_one(pool).await.unwrap());
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@example.com', 'Ann') \
                   RETURNING id";
        let user = UserId::from_uuid(sqlx::query_scalar(sql).fetch_one(pool).await.unwrap());
        World {
            test_db,
            tenant,
            user,
        }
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

    async fn begin(&self, kind: ActorKind) -> Batch<'_> {
        Batch::begin(
            self.db(),
            self.actor(kind),
            self.tenant,
            MembershipRole::Owner,
        )
        .await
        .unwrap()
    }

    async fn stamps(&self) -> Vec<Stamp> {
        let sql = "SELECT actor_kind, outcome, subject_id, proposal_id, ai_model, agent_grant_id \
                   FROM audit_log ORDER BY id";
        sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }
}

fn stamp(
    kind: &str,
    outcome: &str,
    subject: Option<Uuid>,
    proposal: Option<Uuid>,
    model: Option<&str>,
    grant: Option<Uuid>,
) -> Stamp {
    (
        kind.into(),
        outcome.into(),
        subject,
        proposal,
        model.map(str::to_string),
        grant,
    )
}

#[tokio::test]
async fn with_agent_writes_the_agent_kind_and_grant_on_ok_and_failure_rows() {
    let w = World::new().await;
    let (grant, subject) = (Uuid::from_u128(41), Uuid::from_u128(42));
    let mut batch = w.begin(ActorKind::Agent).await.with_agent(grant);
    let output = batch.run(Touch { subject }).await.unwrap();
    assert_eq!(output, subject);
    batch.commit().await.unwrap();
    let batch = w.begin(ActorKind::Agent).await.with_agent(grant);
    let error = AppError::Conflict {
        code: PROBE_CONFLICT,
        message: "Probe failed".into(),
    };
    batch.fail("probe.touch", &json!({}), &error).await;
    let actor = w.actor(ActorKind::Agent);
    execute(
        w.db(),
        actor,
        w.tenant,
        MembershipRole::Owner,
        Touch { subject },
    )
    .await
    .unwrap();
    assert_eq!(
        w.stamps().await,
        [
            stamp("agent", "ok", Some(subject), None, None, Some(grant)),
            stamp("agent", "error", None, None, None, Some(grant)),
            stamp("agent", "ok", Some(subject), None, None, None),
        ]
    );
    w.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn with_agent_and_with_trail_keep_each_other() {
    let w = World::new().await;
    let (grant, proposal, subject) = (
        Uuid::from_u128(51),
        Uuid::from_u128(52),
        Uuid::from_u128(53),
    );
    let mut batch = w
        .begin(ActorKind::Agent)
        .await
        .with_agent(grant)
        .with_trail(proposal, Some("fictional-model".into()));
    batch.run(Touch { subject }).await.unwrap();
    batch.commit().await.unwrap();
    let mut batch = w
        .begin(ActorKind::Human)
        .await
        .with_trail(proposal, Some("fictional-model".into()))
        .with_agent(grant);
    batch.run(Touch { subject }).await.unwrap();
    batch.commit().await.unwrap();
    let mut batch = w.begin(ActorKind::Human).await.with_trail(proposal, None);
    batch.run(Touch { subject }).await.unwrap();
    batch.commit().await.unwrap();
    let model = Some("fictional-model");
    assert_eq!(
        w.stamps().await,
        [
            stamp(
                "agent",
                "ok",
                Some(subject),
                Some(proposal),
                model,
                Some(grant)
            ),
            stamp(
                "human",
                "ok",
                Some(subject),
                Some(proposal),
                model,
                Some(grant)
            ),
            stamp("human", "ok", Some(subject), Some(proposal), None, None),
        ]
    );
    w.test_db.drop_db().await.unwrap();
}
