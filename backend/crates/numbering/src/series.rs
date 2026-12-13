use commands::{Command, CommandCtx};
use db::{Db, DbError};
use kernel::Code;
use kernel::codes::STALE_VERSION;
use kernel::{AppError, AppResult, FieldError, Permission, TenantId};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;

use crate::date::{Date, invalid_date, parse_date};
use crate::template::{Reset, Template, period_key, render, validate};

pub use kernel::codes::INVALID_KIND;
pub const INVALID_NEXT: Code = Code::new("invalid_next");
pub const WOULD_REUSE_NUMBER: Code = Code::new("would_reuse_number");
pub const TEMPLATE_SHARED: Code = Code::new("template_shared");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Invoice,
    Quote,
    CreditNote,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Invoice, Kind::Quote, Kind::CreditNote];

    pub fn as_str(&self) -> &'static str {
        match self {
            Kind::Invoice => "invoice",
            Kind::Quote => "quote",
            Kind::CreditNote => "credit_note",
        }
    }

    pub fn partner(&self) -> Option<Kind> {
        match self {
            Kind::Invoice => Some(Kind::CreditNote),
            Kind::CreditNote => Some(Kind::Invoice),
            Kind::Quote => None,
        }
    }

    pub fn default_template(&self) -> &'static str {
        match self {
            Kind::Invoice => "F-{YYYY}-{SEQ:4}",
            Kind::Quote => "O-{YYYY}-{SEQ:4}",
            Kind::CreditNote => "C-{YYYY}-{SEQ:4}",
        }
    }

    pub fn parse(text: &str) -> AppResult<Kind> {
        match text {
            "invoice" => Ok(Kind::Invoice),
            "quote" => Ok(Kind::Quote),
            "credit_note" => Ok(Kind::CreditNote),
            _ => Err(AppError::BadRequest {
                code: INVALID_KIND,
                message: "Kind must be invoice, quote or credit_note".into(),
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SeriesView {
    pub kind: Kind,
    pub template: String,
    pub reset: Reset,
    pub version: i32,
    pub next_number: String,
    pub period: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Numbering {
    pub series: Vec<SeriesView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateSeries {
    pub kind: Kind,
    pub expected_version: i32,
    pub template: String,
    pub reset: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetNext {
    pub kind: Kind,
    pub period_date: Option<String>,
    pub next: u32,
}

pub struct Series {
    pub template: Template,
    pub text: String,
    pub reset: Reset,
    pub version: i32,
}

pub fn stale_version() -> AppError {
    AppError::Conflict {
        code: STALE_VERSION,
        message: "The numbering series was changed by someone else".into(),
    }
}

pub fn would_reuse_number() -> AppError {
    AppError::Conflict {
        code: WOULD_REUSE_NUMBER,
        message: "A number of this period would be issued again".into(),
    }
}

pub fn invalid_next() -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: "next".into(),
            code: INVALID_NEXT,
            detail: None,
            message: "Next number must be at most 2147483647".into(),
        }],
    }
}

pub fn template_shared() -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: "template".into(),
            code: TEMPLATE_SHARED,
            detail: None,
            message: "Invoices and credit notes need different number formats".into(),
        }],
    }
}

fn series(text: String, reset: &str, version: i32) -> AppResult<Series> {
    let (template, reset) = validate(&text, reset)
        .map_err(|_| AppError::Internal(format!("stored numbering series is invalid: {text}")))?;
    Ok(Series {
        template,
        text,
        reset,
        version,
    })
}

pub async fn load_series(
    conn: &mut PgConnection,
    tenant: TenantId,
    kind: Kind,
) -> AppResult<Series> {
    let row: Option<(String, String, i32)> = sqlx::query_as(
        "SELECT template, reset, version FROM number_series \
         WHERE organization_id = $1 AND kind = $2",
    )
    .bind(tenant.as_uuid())
    .bind(kind.as_str())
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    match row {
        Some((text, reset, version)) => series(text, &reset, version),
        None => series(kind.default_template().into(), Reset::Yearly.as_str(), 0),
    }
}

async fn ensure_own_template(
    conn: &mut PgConnection,
    tenant: TenantId,
    kind: Kind,
    template: &str,
) -> AppResult<()> {
    let Some(other) = kind.partner() else {
        return Ok(());
    };
    if load_series(conn, tenant, other).await?.text == template {
        Err(template_shared())
    } else {
        Ok(())
    }
}

pub(crate) async fn today(conn: &mut PgConnection) -> AppResult<Date> {
    let text: String = sqlx::query_scalar(
        "SELECT to_char((now() AT TIME ZONE 'Europe/Amsterdam')::date, 'YYYY-MM-DD')",
    )
    .fetch_one(conn)
    .await
    .map_err(DbError::from)?;
    parse_date(&text).ok_or_else(|| AppError::Internal(format!("unsupported date {text}")))
}

async fn view(conn: &mut PgConnection, tenant: TenantId, kind: Kind) -> AppResult<SeriesView> {
    let series = load_series(&mut *conn, tenant, kind).await?;
    let date = today(&mut *conn).await?;
    let period = period_key(series.reset, date);
    let last: Option<i32> = sqlx::query_scalar(
        "SELECT last_value FROM number_counters \
         WHERE organization_id = $1 AND kind = $2 AND period = $3",
    )
    .bind(tenant.as_uuid())
    .bind(kind.as_str())
    .bind(&period)
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    let next = i64::from(last.unwrap_or(0)) + 1;
    Ok(SeriesView {
        kind,
        next_number: render(&series.template, date, next),
        template: series.text,
        reset: series.reset,
        version: series.version,
        period,
    })
}

pub async fn get_numbering(db: &Db, tenant: TenantId) -> AppResult<Numbering> {
    let mut tx = db.tenant_tx(tenant).await?;
    let mut series = Vec::new();
    for kind in Kind::ALL {
        series.push(view(tx.conn(), tenant, kind).await?);
    }
    tx.commit().await?;
    Ok(Numbering { series })
}

impl Command for UpdateSeries {
    const NAME: &'static str = "numbering.update_series";
    const PERMISSION: Permission = Permission::OrgManage;
    type Output = SeriesView;

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<SeriesView> {
        let (_, reset) = validate(&self.template, &self.reset)?;
        let tenant = ctx.tenant();
        let conn = ctx.conn();
        ensure_own_template(&mut *conn, tenant, self.kind, &self.template).await?;
        let saved: Option<i32> = if self.expected_version == 0 {
            sqlx::query_scalar(
                "INSERT INTO number_series (organization_id, kind, template, reset) \
                 VALUES ($1, $2, $3, $4) \
                 ON CONFLICT (organization_id, kind) DO NOTHING RETURNING version",
            )
            .bind(tenant.as_uuid())
            .bind(self.kind.as_str())
            .bind(&self.template)
            .bind(reset.as_str())
            .fetch_optional(&mut *conn)
            .await
        } else {
            sqlx::query_scalar(
                "UPDATE number_series SET template = $3, reset = $4, version = version + 1 \
                 WHERE organization_id = $1 AND kind = $2 AND version = $5 RETURNING version",
            )
            .bind(tenant.as_uuid())
            .bind(self.kind.as_str())
            .bind(&self.template)
            .bind(reset.as_str())
            .bind(self.expected_version)
            .fetch_optional(&mut *conn)
            .await
        }
        .map_err(DbError::from)?;
        saved.ok_or_else(stale_version)?;
        view(conn, tenant, self.kind).await
    }
}

impl Command for SetNext {
    const NAME: &'static str = "numbering.set_next";
    const PERMISSION: Permission = Permission::OrgManage;
    type Output = SeriesView;

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<SeriesView> {
        let next = i32::try_from(self.next).map_err(|_| invalid_next())?;
        if next < 1 {
            return Err(would_reuse_number());
        }
        let tenant = ctx.tenant();
        let conn = ctx.conn();
        let date = match &self.period_date {
            Some(text) => parse_date(text).ok_or_else(|| invalid_date("period_date"))?,
            None => today(&mut *conn).await?,
        };
        let series = load_series(&mut *conn, tenant, self.kind).await?;
        let stored: Option<i32> = sqlx::query_scalar(
            "INSERT INTO number_counters (organization_id, kind, period, last_value) \
             VALUES ($1, $2, $3, $4) \
             ON CONFLICT (organization_id, kind, period) \
             DO UPDATE SET last_value = EXCLUDED.last_value \
             WHERE number_counters.last_value <= EXCLUDED.last_value \
             RETURNING last_value",
        )
        .bind(tenant.as_uuid())
        .bind(self.kind.as_str())
        .bind(period_key(series.reset, date))
        .bind(next - 1)
        .fetch_optional(&mut *conn)
        .await
        .map_err(DbError::from)?;
        stored.ok_or_else(would_reuse_number)?;
        view(conn, tenant, self.kind).await
    }
}
