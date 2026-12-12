#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use kernel::codes::INVALID_LOCALE;
use kernel::{Actor, ActorKind, AppError, AppResult, FieldError, Locale, MembershipRole as R};
use kernel::{TenantId, UserId};
use org::{OrganizationLocale, SetDefaultLocale, SetUserLocale, UserLocale};
use sqlx::types::Uuid;

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    ann: UserId,
    bob: UserId,
    outsider: UserId,
}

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
        let mut users = Vec::new();
        for name in ["ann", "bob", "eve"] {
            let sql = "INSERT INTO users (email, display_name) VALUES ($1 || '@x.test', $1) \
                       RETURNING id";
            let id = sqlx::query_scalar(sql).bind(name).fetch_one(pool).await;
            users.push(UserId::from_uuid(id.unwrap()));
        }
        for user in &users[..2] {
            let sql = "INSERT INTO memberships (organization_id, user_id, role) \
                       VALUES ($1, $2, 'member')";
            let query = sqlx::query(sql)
                .bind(orgs[0].as_uuid())
                .bind(user.as_uuid());
            query.execute(pool).await.unwrap();
        }
        World {
            org: orgs[0],
            other: orgs[1],
            ann: users[0],
            bob: users[1],
            outsider: users[2],
            test_db,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn run<C: Command>(
        &self,
        user: UserId,
        kind: ActorKind,
        role: R,
        cmd: C,
    ) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: user,
            kind,
        };
        execute(self.db(), actor, self.org, role, cmd).await
    }

    async fn user_locale(&self, user: UserId) -> String {
        let sql = "SELECT locale FROM users WHERE id = $1";
        let query = sqlx::query_scalar(sql).bind(user.as_uuid());
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn org_locale(&self, org: TenantId) -> String {
        let sql = "SELECT default_locale FROM organizations WHERE id = $1";
        let query = sqlx::query_scalar(sql).bind(org.as_uuid());
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn audit(&self, command: &str) -> Vec<(Uuid, String, Option<String>, String)> {
        let sql = "SELECT actor_user_id, outcome, error_code, input::text FROM audit_log \
                   WHERE command = $1 ORDER BY id";
        let query = sqlx::query_as(sql).bind(command);
        query.fetch_all(self.db().pool()).await.unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn user_locale(locale: &str) -> SetUserLocale {
    SetUserLocale {
        locale: locale.into(),
    }
}

fn default_locale(locale: &str) -> SetDefaultLocale {
    SetDefaultLocale {
        locale: locale.into(),
    }
}

fn invalid_locale<T>() -> AppResult<T> {
    Err(AppError::Validation {
        fields: vec![FieldError {
            field: "locale".into(),
            code: INVALID_LOCALE,
            detail: None,
            message: "Language must be nl or en".into(),
        }],
    })
}

#[tokio::test]
async fn e2_new_users_and_organizations_default_to_dutch() {
    let w = World::new().await;
    for user in [w.ann, w.bob, w.outsider] {
        assert_eq!(w.user_locale(user).await, "nl");
    }
    for org in [w.org, w.other] {
        assert_eq!(w.org_locale(org).await, "nl");
    }
    w.drop().await;
}

#[tokio::test]
async fn e3_set_locale_changes_only_the_acting_user_and_is_audited() {
    let w = World::new().await;
    let set = w
        .run(w.ann, ActorKind::Human, R::Member, user_locale("en"))
        .await;
    assert_eq!(set, Ok(UserLocale { locale: Locale::En }));
    assert_eq!(w.user_locale(w.ann).await, "en");
    assert_eq!(w.user_locale(w.bob).await, "nl");
    let back = w
        .run(w.ann, ActorKind::Human, R::Member, user_locale("nl"))
        .await;
    assert_eq!(back, Ok(UserLocale { locale: Locale::Nl }));
    assert_eq!(w.user_locale(w.ann).await, "nl");
    let rows = w.audit("account.set_locale").await;
    let ok = |input: &str| (w.ann.as_uuid(), "ok".to_string(), None, input.to_string());
    assert_eq!(rows, [ok(r#"{"locale": "en"}"#), ok(r#"{"locale": "nl"}"#)]);
    w.drop().await;
}

#[tokio::test]
async fn e3_every_role_may_set_its_own_locale() {
    let w = World::new().await;
    for role in [R::ReadOnly, R::Bookkeeper, R::Member, R::Admin, R::Owner] {
        let set = w
            .run(w.bob, ActorKind::Human, role, user_locale("en"))
            .await;
        assert_eq!(set, Ok(UserLocale { locale: Locale::En }), "{role:?}");
        assert_eq!(w.user_locale(w.bob).await, "en");
        let reset = w
            .run(w.bob, ActorKind::Human, role, user_locale("nl"))
            .await;
        assert_eq!(reset, Ok(UserLocale { locale: Locale::Nl }), "{role:?}");
    }
    assert_eq!(w.user_locale(w.ann).await, "nl");
    w.drop().await;
}

#[tokio::test]
async fn set_locale_refuses_ai_actors_bad_codes_and_outsiders() {
    let w = World::new().await;
    let ai = w
        .run(w.ann, ActorKind::Ai, R::Owner, user_locale("en"))
        .await;
    assert_eq!(ai.unwrap_err().code(), "permission_denied");
    let ai = w
        .run(w.ann, ActorKind::Ai, R::Owner, user_locale("xx"))
        .await;
    assert_eq!(ai.unwrap_err().code(), "permission_denied");
    for bad in ["EN", "en-GB", "de", "", " nl"] {
        let result = w
            .run(w.ann, ActorKind::Human, R::Owner, user_locale(bad))
            .await;
        assert_eq!(result, invalid_locale(), "{bad}");
    }
    assert_eq!(w.user_locale(w.ann).await, "nl");
    let outsider = w
        .run(w.outsider, ActorKind::Human, R::Owner, user_locale("en"))
        .await;
    assert_eq!(outsider, Err(AppError::NotFound));
    assert_eq!(w.user_locale(w.outsider).await, "nl");
    let rows = w.audit("account.set_locale").await;
    assert_eq!(rows[0].1, "error");
    assert_eq!(rows[0].2.as_deref(), Some("permission_denied"));
    assert_eq!(rows[2].2.as_deref(), Some("validation_failed"));
    assert_eq!(rows.len(), 8);
    w.drop().await;
}

#[tokio::test]
async fn e4_only_managers_change_the_organization_default() {
    let w = World::new().await;
    let denied = w
        .run(w.bob, ActorKind::Human, R::Member, default_locale("en"))
        .await;
    assert_eq!(denied.unwrap_err().code(), "permission_denied");
    assert_eq!(w.org_locale(w.org).await, "nl");
    let set = w
        .run(w.ann, ActorKind::Human, R::Admin, default_locale("en"))
        .await;
    let expected = OrganizationLocale {
        default_locale: Locale::En,
    };
    assert_eq!(set, Ok(expected));
    assert_eq!(w.org_locale(w.org).await, "en");
    assert_eq!(w.org_locale(w.other).await, "nl");
    let bad = w
        .run(w.ann, ActorKind::Human, R::Owner, default_locale("fr"))
        .await;
    assert_eq!(bad, invalid_locale());
    assert_eq!(w.org_locale(w.org).await, "en");
    let back = w
        .run(w.ann, ActorKind::Human, R::Owner, default_locale("nl"))
        .await;
    let expected = OrganizationLocale {
        default_locale: Locale::Nl,
    };
    assert_eq!(back, Ok(expected));
    assert_eq!(w.org_locale(w.org).await, "nl");
    let rows = w.audit("org.set_default_locale").await;
    let outcomes: Vec<&str> = rows.iter().map(|row| row.1.as_str()).collect();
    assert_eq!(outcomes, ["denied", "ok", "error", "ok"]);
    assert_eq!(rows[1].3, r#"{"locale": "en"}"#);
    w.drop().await;
}

#[tokio::test]
async fn set_default_locale_on_a_missing_organization_is_not_found() {
    let w = World::new().await;
    let actor = Actor {
        user_id: w.ann,
        kind: ActorKind::Human,
    };
    let missing = TenantId::new();
    let result = execute(w.db(), actor, missing, R::Owner, default_locale("en")).await;
    assert_eq!(result, Err(AppError::NotFound));
    w.drop().await;
}
