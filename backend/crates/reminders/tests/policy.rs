#![cfg(test)]

pub mod support;

use commands::{PERMISSION_DENIED, execute};
use kernel::Code;
use kernel::{ActorKind, AppError, MembershipRole as R};
use reminders::policy::{
    AUTO_SEND_HUMAN_ONLY, INVALID_RANGE, REAUTH_REQUIRED, STALE_VERSION, auto_send_by,
    validate_policy,
};
use reminders::{PolicyInput, ReminderPolicy, UpdatePolicy};
use support::{World, input_of};

fn defaults() -> PolicyInput {
    PolicyInput {
        expected_version: 1,
        enabled: true,
        level1_days: 7,
        level2_days: 21,
        level3_days: 35,
        min_gap_days: 7,
        auto_send: false,
    }
}

fn fields(error: AppError) -> Vec<(String, &'static str)> {
    match error {
        AppError::Validation { fields } => fields
            .into_iter()
            .map(|field| (field.field, field.code.as_str()))
            .collect(),
        _ => Vec::new(),
    }
}

fn denied(code: Code) -> AppError {
    AppError::Denied { code }
}

#[tokio::test]
async fn r2_the_policy_is_created_with_the_defaults_on_first_read() {
    let w = World::new().await;
    assert_eq!(w.count("SELECT count(*) FROM reminder_policies").await, 0);
    let policy = w.policy().await;
    assert_eq!(input_of(&policy), defaults());
    assert_eq!(policy.auto_send_by, None);
    assert_eq!(policy.level_days(0), None);
    assert_eq!(policy.level_days(1), Some(7));
    assert_eq!(policy.level_days(2), Some(21));
    assert_eq!(policy.level_days(3), Some(35));
    assert_eq!(policy.level_days(4), None);
    assert_eq!(w.policy().await, policy);
    assert_eq!(w.count("SELECT count(*) FROM reminder_policies").await, 1);
    w.drop().await;
}

#[test]
fn r2_the_ranges_are_checked_per_field() {
    assert_eq!(validate_policy(&defaults()), Ok(()));
    let edges = PolicyInput {
        level1_days: 1,
        level2_days: 2,
        level3_days: 365,
        min_gap_days: 60,
        ..defaults()
    };
    assert_eq!(validate_policy(&edges), Ok(()));
    let low = PolicyInput {
        min_gap_days: 1,
        ..defaults()
    };
    assert_eq!(validate_policy(&low), Ok(()));
    let cases = [
        (
            PolicyInput {
                level1_days: 0,
                ..defaults()
            },
            "level1_days",
        ),
        (
            PolicyInput {
                level2_days: 7,
                ..defaults()
            },
            "level2_days",
        ),
        (
            PolicyInput {
                level3_days: 21,
                ..defaults()
            },
            "level3_days",
        ),
        (
            PolicyInput {
                level2_days: 40,
                level3_days: 366,
                ..defaults()
            },
            "level3_days",
        ),
        (
            PolicyInput {
                min_gap_days: 0,
                ..defaults()
            },
            "min_gap_days",
        ),
        (
            PolicyInput {
                min_gap_days: 61,
                ..defaults()
            },
            "min_gap_days",
        ),
    ];
    for (input, field) in cases {
        let error = validate_policy(&input).unwrap_err();
        assert_eq!(
            fields(error),
            [(field.to_string(), INVALID_RANGE.as_str())],
            "{input:?}"
        );
    }
    let all = PolicyInput {
        level1_days: 0,
        level2_days: 0,
        level3_days: 0,
        min_gap_days: 0,
        ..defaults()
    };
    let named: Vec<String> = fields(validate_policy(&all).unwrap_err())
        .into_iter()
        .map(|(field, _)| field)
        .collect();
    assert_eq!(
        named,
        ["level1_days", "level2_days", "level3_days", "min_gap_days"]
    );
}

#[tokio::test]
async fn r2_an_update_is_validated_and_stored_with_a_new_version() {
    let w = World::new().await;
    let invalid = UpdatePolicy {
        input: PolicyInput {
            level2_days: 3,
            level1_days: 5,
            ..defaults()
        },
        recent_auth: true,
    };
    let error = w.run(invalid).await.unwrap_err();
    assert_eq!(
        fields(error),
        [("level2_days".to_string(), INVALID_RANGE.as_str())]
    );
    let updated = w
        .set_policy(|input| {
            input.enabled = false;
            input.level1_days = 3;
            input.level2_days = 10;
            input.level3_days = 30;
            input.min_gap_days = 5;
        })
        .await;
    let expected = PolicyInput {
        expected_version: 2,
        enabled: false,
        level1_days: 3,
        level2_days: 10,
        level3_days: 30,
        min_gap_days: 5,
        auto_send: false,
    };
    assert_eq!(input_of(&updated), expected);
    assert_eq!(w.policy().await, updated);
    let sql = "SELECT count(*) FROM audit_log WHERE command = 'reminders.update_policy' \
               AND outcome = 'ok'";
    assert_eq!(w.count(sql).await, 1);
    w.drop().await;
}

#[tokio::test]
async fn r2_a_stale_version_is_a_conflict() {
    let w = World::new().await;
    w.policy().await;
    w.set_policy(|input| input.min_gap_days = 9).await;
    let stale = UpdatePolicy {
        input: defaults(),
        recent_auth: true,
    };
    let error = w.run(stale).await.unwrap_err();
    assert_eq!(error.code(), STALE_VERSION);
    assert_eq!(error.status_code(), 409);
    assert_eq!(w.policy().await.min_gap_days, 9);
    w.drop().await;
}

#[tokio::test]
async fn r2_only_org_managers_change_the_policy() {
    let w = World::new().await;
    w.policy().await;
    let update = UpdatePolicy {
        input: defaults(),
        recent_auth: true,
    };
    let actor = w.actor(ActorKind::Human);
    let refused = execute(w.db(), actor, w.org, R::Member, update).await;
    assert_eq!(refused, Err(denied(PERMISSION_DENIED)));
    w.drop().await;
}

#[tokio::test]
async fn r2_turning_auto_send_on_needs_a_recent_sign_in_and_records_the_user() {
    let w = World::new().await;
    w.policy().await;
    let on = |recent_auth: bool, expected_version: i32| UpdatePolicy {
        input: PolicyInput {
            expected_version,
            auto_send: true,
            ..defaults()
        },
        recent_auth,
    };
    let refused = w.run(on(false, 1)).await;
    assert_eq!(refused, Err(denied(REAUTH_REQUIRED)));
    assert!(!w.policy().await.auto_send);
    let enabled = w.run(on(true, 1)).await.unwrap();
    assert!(enabled.auto_send);
    assert_eq!(enabled.auto_send_by, Some(w.user.as_uuid()));
    let kept = w.run(on(false, 2)).await.unwrap();
    assert_eq!(kept.auto_send_by, Some(w.user.as_uuid()));
    assert_eq!(kept.version, 3);
    let off = UpdatePolicy {
        input: PolicyInput {
            expected_version: 3,
            ..defaults()
        },
        recent_auth: false,
    };
    let disabled = w.run(off).await.unwrap();
    assert!(!disabled.auto_send);
    assert_eq!(disabled.auto_send_by, None);
    w.drop().await;
}

#[tokio::test]
async fn r2_an_ai_or_agent_can_never_turn_auto_send_on() {
    let w = World::new().await;
    w.policy().await;
    for kind in [ActorKind::Ai, ActorKind::Agent] {
        let update = UpdatePolicy {
            input: PolicyInput {
                auto_send: true,
                ..defaults()
            },
            recent_auth: true,
        };
        let refused = execute(w.db(), w.actor(kind), w.org, R::Owner, update).await;
        let error = refused.unwrap_err();
        assert_eq!(error, denied(AUTO_SEND_HUMAN_ONLY));
        assert_eq!(error.status_code(), 403);
    }
    let policy = w.policy().await;
    assert!(!policy.auto_send);
    assert_eq!(policy.version, 1);
    w.drop().await;
}

#[test]
fn r2_auto_send_by_keeps_the_user_who_turned_it_on() {
    let user = kernel::UserId::from_uuid(uuid::Uuid::from_u128(5));
    let first = uuid::Uuid::from_u128(9);
    let current = ReminderPolicy {
        enabled: true,
        level1_days: 7,
        level2_days: 21,
        level3_days: 35,
        min_gap_days: 7,
        auto_send: true,
        auto_send_by: Some(first),
        updated_at: "2026-01-05T00:00:00.000000Z".into(),
        version: 4,
    };
    let keep = UpdatePolicy {
        input: PolicyInput {
            auto_send: true,
            ..defaults()
        },
        recent_auth: false,
    };
    let by = auto_send_by(&current, &keep, (ActorKind::Ai, user));
    assert_eq!(by, Ok(Some(first)));
    let off = ReminderPolicy {
        auto_send: false,
        auto_send_by: None,
        ..current
    };
    let by = auto_send_by(&off, &keep, (ActorKind::Human, user));
    assert_eq!(by, Err(denied(REAUTH_REQUIRED)));
}

#[tokio::test]
async fn r1_the_database_checks_the_policy_ranges() {
    let w = World::new().await;
    w.policy().await;
    let updates = [
        "level1_days = 0",
        "level2_days = 7",
        "level3_days = 21",
        "level3_days = 366",
        "min_gap_days = 0",
        "min_gap_days = 61",
        "auto_send = true",
    ];
    for update in updates {
        let sql = format!("UPDATE reminder_policies SET {update}");
        let failed = sqlx::query(&sql).execute(w.db().pool()).await;
        assert!(failed.is_err(), "{update}");
    }
    w.drop().await;
}
