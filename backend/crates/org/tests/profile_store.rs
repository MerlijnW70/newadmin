#![cfg(test)]

use commands::batch::PERMISSION_DENIED;
use commands::{Command, execute};
use db::{Db, TestDb};
use kernel::UserId;
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, Permission, TenantId};
use org::profile::{INVOICING_FIELDS, STALE_NOUN};
use org::{
    OrganizationProfile, ProfileAddressInput, ProfileInput, UpdateProfile, ValidProfile,
    get_profile, missing_for_invoicing,
};
use profile_world::{bad_check, complete, empty, iban, normalized, s};
use serde_json::{Value, json};

#[path = "support/profile_world.rs"]
pub mod profile_world;

fn all_missing() -> Vec<String> {
    INVOICING_FIELDS.iter().map(|f| f.to_string()).collect()
}

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    user: UserId,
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
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            org: orgs[0],
            other: orgs[1],
            user: UserId::from_uuid(user),
            test_db,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn update(
        &self,
        org: TenantId,
        role: R,
        version: i32,
        profile: ProfileInput,
    ) -> AppResult<OrganizationProfile> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        let cmd = UpdateProfile {
            expected_version: version,
            profile,
        };
        execute(self.db(), actor, org, role, cmd).await
    }

    async fn audit(&self) -> Vec<(String, Option<String>, Value)> {
        let sql = "SELECT outcome, error_code, input::text FROM audit_log \
                   WHERE command = 'org.update_profile' ORDER BY id";
        let query = sqlx::query_as(sql);
        let rows: Vec<(String, Option<String>, String)> =
            query.fetch_all(self.db().pool()).await.unwrap();
        let parse = |(outcome, code, input): (String, Option<String>, String)| {
            (outcome, code, serde_json::from_str(&input).unwrap())
        };
        rows.into_iter().map(parse).collect()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

#[tokio::test]
async fn e3_a_new_organization_has_an_empty_profile() {
    let w = World::new().await;
    let profile = get_profile(w.db(), w.org).await.unwrap();
    assert_eq!(profile, OrganizationProfile::new(empty(), 1));
    assert_eq!(profile.legal_name, None);
    assert_eq!(profile.address.country_code, "NL");
    assert_eq!(profile.version, 1);
    let expected = "legal_name address.street address.postal_code address.city vat_number \
                    coc_number iban";
    assert_eq!(profile.missing_for_invoicing.join(" "), expected);
    let missing = get_profile(w.db(), TenantId::new()).await;
    assert_eq!(missing, Err(AppError::NotFound));
    w.drop().await;
}

#[tokio::test]
async fn e4_a_complete_profile_is_stored_once_per_version() {
    let w = World::new().await;
    let saved = w.update(w.org, R::Owner, 1, complete()).await.unwrap();
    assert_eq!(saved, OrganizationProfile::new(normalized(), 2));
    assert!(saved.missing_for_invoicing.is_empty());
    assert_eq!(get_profile(w.db(), w.org).await, Ok(saved.clone()));
    let stale = w.update(w.org, R::Owner, 1, complete()).await;
    assert_eq!(stale, Err(AppError::stale_version(STALE_NOUN)));
    assert_eq!(AppError::stale_version(STALE_NOUN).code(), "stale_version");
    let cleared = w.update(w.org, R::Admin, 2, ProfileInput::default()).await;
    assert_eq!(cleared, Ok(OrganizationProfile::new(empty(), 3)));
    let rows = w.audit().await;
    let outcomes: Vec<(&str, Option<&str>)> = rows
        .iter()
        .map(|r| (r.0.as_str(), r.1.as_deref()))
        .collect();
    assert_eq!(
        outcomes,
        [("ok", None), ("error", Some("stale_version")), ("ok", None)]
    );
    let expected = json!({ "expected_version": 1, "profile": normalized() });
    assert_eq!(rows[0].2, expected);
    assert_eq!(
        rows[0].2["profile"]["iban"],
        json!(iban("NL", "ZZZZ0000000001"))
    );
    w.drop().await;
}

#[tokio::test]
async fn e5_every_field_error_is_reported_at_once() {
    let w = World::new().await;
    let input = ProfileInput {
        vat_number: s("NL123"),
        iban: Some(bad_check(&iban("NL", "ZZZZ0000000001"))),
        bic: s("ABC"),
        website: s("ftp://x"),
        coc_number: s("123"),
        address: ProfileAddressInput {
            country_code: s("NL"),
            ..ProfileAddressInput::default()
        },
        ..ProfileInput::default()
    };
    let result = w.update(w.org, R::Owner, 1, input.clone()).await;
    let Err(AppError::Validation { fields }) = result else {
        unreachable!()
    };
    let found: Vec<(&str, &str)> = fields
        .iter()
        .map(|f| (f.field.as_str(), f.code.as_str()))
        .collect();
    let expected = [
        ("vat_number", "invalid_vat_number"),
        ("coc_number", "invalid_coc_number"),
        ("iban", "invalid_iban"),
        ("bic", "invalid_bic"),
        ("website", "invalid_url"),
    ];
    assert_eq!(found, expected);
    let rows = w.audit().await;
    assert_eq!(rows[0].1.as_deref(), Some("validation_failed"));
    assert_eq!(
        rows[0].2,
        json!({ "expected_version": 1, "profile": input })
    );
    assert_eq!(get_profile(w.db(), w.org).await.unwrap().version, 1);
    w.drop().await;
}

#[tokio::test]
async fn e6_only_managers_update_and_tenants_stay_apart() {
    let w = World::new().await;
    for role in [R::Member, R::Bookkeeper, R::ReadOnly] {
        let denied = w.update(w.org, role, 1, complete()).await;
        let code = AppError::Denied {
            code: PERMISSION_DENIED,
        };
        assert_eq!(denied, Err(code), "{role:?}");
    }
    assert_eq!(get_profile(w.db(), w.org).await.unwrap().version, 1);
    w.update(w.org, R::Owner, 1, complete()).await.unwrap();
    let other = get_profile(w.db(), w.other).await.unwrap();
    assert_eq!(other, OrganizationProfile::new(empty(), 1));
    let edit = ProfileInput {
        legal_name: s("Beta"),
        ..ProfileInput::default()
    };
    let beta = w.update(w.other, R::Owner, 1, edit).await.unwrap();
    assert_eq!(beta.legal_name.as_deref(), Some("Beta"));
    assert_eq!(beta.version, 2);
    let alpha = get_profile(w.db(), w.org).await.unwrap();
    assert_eq!(alpha, OrganizationProfile::new(normalized(), 2));
    let missing = w.update(TenantId::new(), R::Owner, 1, complete()).await;
    assert_eq!(missing, Err(AppError::NotFound));
    w.drop().await;
}

#[test]
fn command_metadata_is_fixed() {
    assert_eq!(UpdateProfile::NAME, "org.update_profile");
    assert_eq!(UpdateProfile::PERMISSION, Permission::OrgManage);
}

#[test]
fn missing_for_invoicing_names_each_absent_field_in_order() {
    assert_eq!(missing_for_invoicing(&normalized()), Vec::<String>::new());
    assert_eq!(missing_for_invoicing(&empty()), all_missing());
    let clears: [fn(&mut ValidProfile); 7] = [
        |p| p.legal_name = None,
        |p| p.address.street = None,
        |p| p.address.postal_code = None,
        |p| p.address.city = None,
        |p| p.vat_number = None,
        |p| p.coc_number = None,
        |p| p.iban = None,
    ];
    for (clear, field) in clears.iter().zip(INVOICING_FIELDS) {
        let mut profile = normalized();
        clear(&mut profile);
        assert_eq!(missing_for_invoicing(&profile), [field]);
    }
    let optional = ValidProfile {
        bic: None,
        email: None,
        phone: None,
        website: None,
        ..normalized()
    };
    assert!(missing_for_invoicing(&optional).is_empty());
}
