use commands::batch::PERMISSION_DENIED;
use commands::{Command, CommandCtx};
use db::{Db, DbError, TestDb};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole, Permission, TenantId, UserId};
use serde::Serialize;
use sqlx::types::Uuid;

#[derive(Serialize)]
pub struct WriteProbe {
    pub label: String,
}

impl Command for WriteProbe {
    const NAME: &'static str = "probe.write";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = (i32, Actor, TenantId, MembershipRole);

    async fn run(
        self,
        ctx: &mut CommandCtx<'_>,
    ) -> AppResult<(i32, Actor, TenantId, MembershipRole)> {
        let id = insert_probe(ctx, &self.label).await?;
        Ok((id, ctx.actor(), ctx.tenant(), ctx.role()))
    }
}

pub async fn insert_probe(ctx: &mut CommandCtx<'_>, label: &str) -> AppResult<i32> {
    let tenant = ctx.tenant();
    let sql = "INSERT INTO probes (organization_id, label) VALUES ($1, $2) RETURNING id";
    let id = sqlx::query_scalar(sql)
        .bind(tenant.as_uuid())
        .bind(label)
        .fetch_one(ctx.conn())
        .await
        .map_err(DbError::from)?;
    Ok(id)
}

pub type S = String;
pub type AuditRow = (Uuid, Option<Uuid>, S, S, S, Option<S>, S);

pub struct World {
    pub test_db: TestDb,
    pub tenant: TenantId,
    pub other: TenantId,
    pub user: UserId,
}

impl World {
    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub fn actor(&self, kind: ActorKind) -> Actor {
        Actor {
            user_id: self.user,
            kind,
        }
    }

    pub async fn run<C: Command>(&self, role: MembershipRole, cmd: C) -> AppResult<C::Output> {
        let actor = self.actor(ActorKind::Human);
        commands::execute(self.db(), actor, self.tenant, role, cmd).await
    }

    pub async fn audit_rows(&self) -> Vec<AuditRow> {
        let sql = "SELECT organization_id, actor_user_id, actor_kind, command, outcome, \
                   error_code, input::text FROM audit_log ORDER BY id";
        let query = sqlx::query_as(sql);
        query.fetch_all(self.db().pool()).await.unwrap()
    }

    pub async fn probe_labels(&self) -> Vec<(Uuid, String)> {
        let sql = "SELECT organization_id, label FROM probes ORDER BY id";
        let query = sqlx::query_as(sql);
        query.fetch_all(self.db().pool()).await.unwrap()
    }

    pub async fn org_name(&self, org: TenantId) -> String {
        let sql = "SELECT name FROM organizations WHERE id = $1";
        let query = sqlx::query_scalar(sql).bind(org.as_uuid());
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    pub async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

pub async fn system(db: &Db, sql: &str) {
    let mut tx = db.system_tx().await.unwrap();
    sqlx::raw_sql(sql).execute(tx.conn()).await.unwrap();
    tx.commit().await.unwrap();
}

pub async fn insert_org(db: &Db, slug: &str) -> TenantId {
    let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
    let query = sqlx::query_scalar(sql).bind(slug);
    TenantId::from_uuid(query.fetch_one(db.pool()).await.unwrap())
}

pub async fn world() -> World {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let tenant = insert_org(db, "alpha").await;
    let other = insert_org(db, "beta").await;
    let sql =
        "INSERT INTO users (email, display_name) VALUES ('ann@example.com', 'Ann') RETURNING id";
    let user = UserId::from_uuid(sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap());
    system(
        db,
        "CREATE TABLE probes (id serial PRIMARY KEY, organization_id uuid NOT NULL, label text NOT NULL); \
         GRANT SELECT, INSERT ON probes TO app_tenant; \
         GRANT USAGE ON SEQUENCE probes_id_seq TO app_tenant;",
    )
    .await;
    World {
        test_db,
        tenant,
        other,
        user,
    }
}

pub fn denied() -> AppError {
    AppError::Denied {
        code: PERMISSION_DENIED,
    }
}
