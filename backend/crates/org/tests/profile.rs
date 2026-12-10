#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use kernel::UserId;
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, Permission, TenantId};
use org::profile::{INVOICING_FIELDS, MAX_WEBSITE_CHARS, WEBSITE_SCHEMES, stale_version, validate};
use org::{
    OrganizationProfile, ProfileAddress, ProfileAddressInput, ProfileInput, UpdateProfile,
    ValidProfile, get_profile, missing_for_invoicing,
};
use serde_json::{Value, json};

type Setter = fn(&mut ProfileInput, Option<String>);

fn numeric(text: &str) -> String {
    let digit = |c: char| match c {
        '0'..='9' => c.to_string(),
        _ => (u32::from(c) - u32::from('A') + 10).to_string(),
    };
    text.chars().map(digit).collect()
}

fn mod97(digits: &str) -> u64 {
    let mut rest = String::new();
    for chunk in digits.as_bytes().chunks(7) {
        rest.push_str(std::str::from_utf8(chunk).unwrap());
        rest = (rest.parse::<u64>().unwrap() % 97).to_string();
    }
    rest.parse().unwrap()
}

fn iban(country: &str, bban: &str) -> String {
    let check = 98 - mod97(&numeric(&format!("{bban}{country}00")));
    format!("{country}{check:02}{bban}")
}

fn bad_check(iban: &str) -> String {
    let check: u32 = iban[2..4].parse().unwrap();
    format!("{}{:02}{}", &iban[..2], (check + 1) % 100, &iban[4..])
}

fn s(value: &str) -> Option<String> {
    Some(value.to_string())
}

fn complete() -> ProfileInput {
    let spaced = iban("NL", "ZZZZ0000000001").to_lowercase();
    let spaced = format!("{} {}", &spaced[..9], &spaced[9..]);
    ProfileInput {
        legal_name: s("  Acme Holding BV "),
        address: ProfileAddressInput {
            street: s(" Main 1 "),
            postal_code: s("1234ab"),
            city: s(" Amsterdam "),
            country_code: s("nl"),
        },
        vat_number: s(" nl 1234.56.789.b01 "),
        coc_number: s("1234 5678"),
        iban: s(&spaced),
        bic: s(" zzzz nl 2a "),
        email: s(" Info@Example.NL "),
        phone: s(" +31 20 123 "),
        website: s(" https://example.test "),
    }
}

fn normalized() -> ValidProfile {
    ValidProfile {
        legal_name: s("Acme Holding BV"),
        address: ProfileAddress {
            street: s("Main 1"),
            postal_code: s("1234 AB"),
            city: s("Amsterdam"),
            country_code: "NL".into(),
        },
        vat_number: s("NL123456789B01"),
        coc_number: s("12345678"),
        iban: Some(iban("NL", "ZZZZ0000000001")),
        bic: s("ZZZZNL2A"),
        email: s("info@example.nl"),
        phone: s("+31 20 123"),
        website: s("https://example.test"),
    }
}

fn empty() -> ValidProfile {
    ValidProfile {
        address: ProfileAddress {
            country_code: "NL".into(),
            ..ProfileAddress::default()
        },
        ..ValidProfile::default()
    }
}

fn all_missing() -> Vec<String> {
    INVOICING_FIELDS.iter().map(|f| f.to_string()).collect()
}

fn ok(edit: impl Fn(&mut ProfileInput)) -> ValidProfile {
    let mut input = ProfileInput::default();
    edit(&mut input);
    validate(&input).unwrap()
}

fn codes(edit: impl Fn(&mut ProfileInput)) -> Vec<(String, &'static str)> {
    let mut input = ProfileInput::default();
    edit(&mut input);
    let Err(AppError::Validation { fields }) = validate(&input) else {
        unreachable!("{input:?} must fail")
    };
    fields.into_iter().map(|f| (f.field, f.code)).collect()
}

fn rejects(field: &str, code: &'static str, edit: impl Fn(&mut ProfileInput)) {
    assert_eq!(codes(edit), [(field.to_string(), code)]);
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
    assert_eq!(stale, Err(stale_version()));
    assert_eq!(stale_version().code(), "stale_version");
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
    let found: Vec<(&str, &str)> = fields.iter().map(|f| (f.field.as_str(), f.code)).collect();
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
            code: "permission_denied",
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

#[test]
fn blank_fields_become_none() {
    assert_eq!(validate(&complete()), Ok(normalized()));
    let blank = ok(|p| {
        p.legal_name = s("  ");
        p.address.street = s(" ");
        p.address.postal_code = s(" ");
        p.address.city = s("");
        p.vat_number = s(" .- ");
        p.coc_number = s("  ");
        p.iban = s(" ");
        p.bic = s("  ");
        p.email = s(" ");
        p.phone = s(" ");
        p.website = s("  ");
    });
    assert_eq!(blank, empty());
    assert_eq!(validate(&ProfileInput::default()), Ok(empty()));
}

#[test]
fn text_fields_are_trimmed_and_limited() {
    let cases: [(&str, usize, Setter); 3] = [
        ("legal_name", 200, |p, v| p.legal_name = v),
        ("address.street", 200, |p, v| p.address.street = v),
        ("address.city", 100, |p, v| p.address.city = v),
    ];
    for (field, max, set) in cases {
        let longest = "é".repeat(max);
        let valid = ok(|p| set(p, Some(format!(" {longest} "))));
        let stored = [valid.legal_name, valid.address.street, valid.address.city];
        assert!(stored.contains(&Some(longest.clone())), "{field}");
        rejects(field, "invalid_length", |p| {
            set(p, Some("x".repeat(max + 1)))
        });
    }
}

#[test]
fn country_decides_the_postal_code_and_coc_rules() {
    let dutch = ok(|p| p.address.postal_code = s(" 1234ab "));
    assert_eq!(dutch.address.postal_code, s("1234 AB"));
    let code = "invalid_postal_code";
    rejects("address.postal_code", code, |p| {
        p.address.postal_code = s("10115")
    });
    let german = ok(|p| {
        p.address.postal_code = s(" 10115 ");
        p.coc_number = s("HRB 1234");
        p.address.country_code = s("de");
    });
    assert_eq!(german.address.postal_code, s("10115"));
    assert_eq!(german.coc_number, s("HRB1234"));
    assert_eq!(german.address.country_code, "DE");
    rejects("coc_number", "invalid_coc_number", |p| {
        p.coc_number = s("HRB 1234")
    });
    let code = "invalid_country";
    rejects("address.country_code", code, |p| {
        p.address.country_code = s("NLD")
    });
}

#[test]
fn bank_details_are_normalized_and_checked() {
    let nl = iban("NL", "ZZZZ0000000001");
    let lower = format!(" {} ", nl.to_lowercase());
    assert_eq!(ok(|p| p.iban = s(&lower)).iban, Some(nl.clone()));
    let dollar = format!("{}$", &nl[..17]);
    for bad in [bad_check(&nl), nl[..17].to_string(), dollar] {
        rejects("iban", "invalid_iban", |p| p.iban = s(&bad));
    }
    for (raw, clean) in [(" zzzz nl 2a ", "ZZZZNL2A"), ("ZZZZNL2A123", "ZZZZNL2A123")] {
        assert_eq!(ok(|p| p.bic = s(raw)).bic, s(clean), "{raw}");
    }
    let bad = "ABC ZZZZNL2 ZZZZNL2A1 ZZZZNL2A12 ZZZZNL2A1234 ZZZZNL2$ ZZZZNLÄA";
    for bad in bad.split(' ') {
        rejects("bic", "invalid_bic", |p| p.bic = s(bad));
    }
}

#[test]
fn contact_fields_reuse_the_client_rules() {
    let valid = ok(|p| {
        p.email = s(" A@B.NL ");
        p.phone = s(" 020-123 ");
        p.vat_number = s("de-123456789");
    });
    assert_eq!(valid.email, s("a@b.nl"));
    assert_eq!(valid.phone, s("020-123"));
    assert_eq!(valid.vat_number, s("DE123456789"));
    rejects("email", "invalid_email", |p| p.email = s("x"));
    rejects("phone", "invalid_phone", |p| p.phone = s("12a"));
    rejects("vat_number", "invalid_vat_number", |p| {
        p.vat_number = s("NL123")
    });
}

#[test]
fn websites_need_an_http_scheme_and_at_most_two_hundred_characters() {
    assert_eq!(WEBSITE_SCHEMES, ["https://", "http://"]);
    assert_eq!(MAX_WEBSITE_CHARS, 200);
    let longest = format!("https://{}", "w".repeat(192));
    let cases = [(" http://x ", "http://x"), ("https://x", "https://x")];
    for (raw, clean) in cases
        .into_iter()
        .chain([(longest.as_str(), longest.as_str())])
    {
        assert_eq!(ok(|p| p.website = s(raw)).website, s(clean), "{raw}");
    }
    let too_long = format!("{longest}w");
    for bad in ["ftp://x", "example.test", "HTTPS://x", "http:/x", &too_long] {
        rejects("website", "invalid_url", |p| p.website = s(bad));
    }
}

#[test]
fn every_failing_field_is_collected_in_order() {
    let input = ProfileInput {
        legal_name: s(&"x".repeat(201)),
        address: ProfileAddressInput {
            street: s(&"x".repeat(201)),
            postal_code: s("1"),
            city: s(&"x".repeat(101)),
            country_code: s("N"),
        },
        vat_number: s("X"),
        coc_number: s("1-2"),
        iban: s("NL00"),
        bic: s("X"),
        email: s("x"),
        phone: s("x"),
        website: s("x"),
    };
    let Err(AppError::Validation { fields }) = validate(&input) else {
        unreachable!()
    };
    let expected = [
        (
            "legal_name",
            "invalid_length",
            "Legal name must be 1 to 200 characters",
        ),
        ("address.street", "invalid_length", "Street is too long"),
        ("address.city", "invalid_length", "City is too long"),
        (
            "address.country_code",
            "invalid_country",
            "Country is invalid",
        ),
        ("vat_number", "invalid_vat_number", "VAT number is invalid"),
        ("coc_number", "invalid_coc_number", "KvK number is invalid"),
        ("iban", "invalid_iban", "IBAN is invalid"),
        ("bic", "invalid_bic", "BIC is invalid"),
        ("email", "invalid_email", "Email address is invalid"),
        ("phone", "invalid_phone", "Phone number is invalid"),
        (
            "website",
            "invalid_url",
            "Website must be an http or https address",
        ),
    ];
    let found: Vec<(&str, &str, &str)> = fields
        .iter()
        .map(|f| (f.field.as_str(), f.code, f.message.as_str()))
        .collect();
    assert_eq!(found, expected);
}
