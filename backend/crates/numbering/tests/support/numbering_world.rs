use commands::{Command, execute};
use db::{Db, TestDb};
use documents::DocumentKind;
use kernel::Code;
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R};
use kernel::{TenantId, UserId};
use numbering::{Reset, SeriesView, SetNext, UpdateSeries, allocate};

pub struct World {
    pub test_db: TestDb,
    pub org: TenantId,
    pub other: TenantId,
    pub user: UserId,
}

pub fn field_codes<T: std::fmt::Debug>(result: AppResult<T>) -> Vec<(String, &'static str)> {
    match result.unwrap_err() {
        AppError::Validation { fields } => fields
            .into_iter()
            .map(|f| (f.field, f.code.as_str()))
            .collect(),
        _ => Vec::new(),
    }
}

pub fn one(field: &str, code: Code) -> Vec<(String, &'static str)> {
    vec![(field.to_string(), code.as_str())]
}

pub fn update(kind: DocumentKind, version: i32, template: &str, reset: &str) -> UpdateSeries {
    UpdateSeries {
        kind,
        expected_version: version,
        template: template.into(),
        reset: reset.into(),
    }
}

pub fn set_next(kind: DocumentKind, period_date: Option<&str>, next: u32) -> SetNext {
    SetNext {
        kind,
        period_date: period_date.map(String::from),
        next,
    }
}

impl World {
    pub async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let mut orgs = Vec::new();
        for slug in ["alpha", "beta"] {
            let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
            let id = sqlx::query_scalar(sql).bind(slug).fetch_one(pool).await;
            orgs.push(TenantId::from_uuid(id.unwrap()));
        }
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            org: orgs[0],
            other: orgs[1],
            user: UserId::from_uuid(user),
            test_db,
        }
    }

    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub async fn run<C: Command>(&self, org: TenantId, role: R, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, org, role, cmd).await
    }

    pub async fn allocate(
        &self,
        org: TenantId,
        kind: DocumentKind,
        date: &str,
    ) -> AppResult<String> {
        let mut tx = self.db().tenant_tx(org).await?;
        let number = allocate(tx.conn(), org, kind, date).await?;
        tx.commit().await?;
        Ok(number)
    }

    pub async fn numbers(
        &self,
        org: TenantId,
        kind: DocumentKind,
        date: &str,
        count: usize,
    ) -> Vec<String> {
        let mut numbers = Vec::new();
        for _ in 0..count {
            numbers.push(self.allocate(org, kind, date).await.unwrap());
        }
        numbers
    }

    pub async fn today(&self) -> (String, String, String) {
        let sql = "SELECT to_char(d, 'YYYY'), to_char(d, 'YYYY-MM'), to_char(d, 'YYYYMM') \
                   FROM (SELECT (now() AT TIME ZONE 'Europe/Amsterdam')::date AS d) t";
        sqlx::query_as(sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    pub async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

pub fn view(
    kind: DocumentKind,
    template: &str,
    reset: Reset,
    version: i32,
    period: &str,
    next: String,
) -> SeriesView {
    SeriesView {
        kind,
        template: template.into(),
        reset,
        version,
        next_number: next,
        period: period.into(),
    }
}
