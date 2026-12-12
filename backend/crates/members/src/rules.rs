use std::sync::LazyLock;

use kernel::codes::INVALID_ROLE;
use kernel::{AppError, AppResult, FieldError, MembershipRole};

use crate::codes;

pub const OWNER_ONLY: AppError = AppError::Denied {
    code: codes::OWNER_ONLY,
};

pub static LAST_OWNER: LazyLock<AppError> = LazyLock::new(|| AppError::Conflict {
    code: codes::LAST_OWNER,
    message: "An organization needs at least one owner".into(),
});

pub const INVITATION_TTL_DAYS: i32 = 7;

pub fn check_owner_rule(
    actor_role: MembershipRole,
    target_current_role: Option<MembershipRole>,
    new_role: Option<MembershipRole>,
) -> AppResult<()> {
    let owner = Some(MembershipRole::Owner);
    let touches_owner = target_current_role == owner || new_role == owner;
    if actor_role != MembershipRole::Owner && touches_owner {
        return Err(OWNER_ONLY);
    }
    Ok(())
}

pub fn check_last_owner(
    current: MembershipRole,
    new_role: Option<MembershipRole>,
    owners: usize,
) -> AppResult<()> {
    let leaves_owners = current == MembershipRole::Owner && new_role != Some(MembershipRole::Owner);
    if leaves_owners && owners <= 1 {
        return Err(LAST_OWNER.clone());
    }
    Ok(())
}

pub fn parse_role(text: &str) -> Result<MembershipRole, FieldError> {
    text.parse().map_err(|_| FieldError {
        field: "role".into(),
        code: INVALID_ROLE,
        detail: None,
        message: "Role must be owner, admin, member, bookkeeper or readonly".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kernel::codes::INVALID_ROLE;

    use MembershipRole as R;

    const ROLES: [MembershipRole; 5] = [R::Owner, R::Admin, R::Member, R::Bookkeeper, R::ReadOnly];

    fn options() -> Vec<Option<MembershipRole>> {
        let mut options = vec![None];
        options.extend(ROLES.map(Some));
        options
    }

    #[test]
    fn owners_may_touch_every_role() {
        for target in options() {
            for new in options() {
                assert_eq!(check_owner_rule(R::Owner, target, new), Ok(()));
            }
        }
    }

    #[test]
    fn non_owners_may_not_touch_owners() {
        for actor in [R::Admin, R::Member, R::Bookkeeper, R::ReadOnly] {
            for target in options() {
                for new in options() {
                    let touches = target == Some(R::Owner) || new == Some(R::Owner);
                    let expected = if touches { Err(OWNER_ONLY) } else { Ok(()) };
                    assert_eq!(check_owner_rule(actor, target, new), expected, "{actor:?}");
                }
            }
        }
    }

    #[test]
    fn non_owner_cases_spelled_out() {
        let admin = R::Admin;
        assert_eq!(
            check_owner_rule(admin, None, Some(R::Owner)),
            Err(OWNER_ONLY)
        );
        assert_eq!(
            check_owner_rule(admin, Some(R::Owner), None),
            Err(OWNER_ONLY)
        );
        assert_eq!(
            check_owner_rule(admin, Some(R::Owner), Some(R::Admin)),
            Err(OWNER_ONLY)
        );
        assert_eq!(
            check_owner_rule(admin, Some(R::Member), Some(R::Owner)),
            Err(OWNER_ONLY)
        );
        assert_eq!(check_owner_rule(admin, None, Some(R::Bookkeeper)), Ok(()));
        assert_eq!(check_owner_rule(admin, Some(R::Member), None), Ok(()));
        assert_eq!(check_owner_rule(R::ReadOnly, None, None), Ok(()));
    }

    #[test]
    fn errors_have_their_codes_and_messages() {
        assert_eq!(
            OWNER_ONLY,
            AppError::Denied {
                code: codes::OWNER_ONLY
            }
        );
        assert_eq!(
            *LAST_OWNER,
            AppError::Conflict {
                code: codes::LAST_OWNER,
                message: "An organization needs at least one owner".into(),
            }
        );
        assert_eq!(INVITATION_TTL_DAYS, 7);
    }

    #[test]
    fn the_last_owner_cannot_leave_the_owner_role() {
        let last = Err(LAST_OWNER.clone());
        for new in [None, Some(R::Admin), Some(R::ReadOnly)] {
            assert_eq!(check_last_owner(R::Owner, new, 1), last);
            assert_eq!(check_last_owner(R::Owner, new, 0), last);
            assert_eq!(check_last_owner(R::Owner, new, 2), Ok(()));
        }
        assert_eq!(check_last_owner(R::Owner, Some(R::Owner), 1), Ok(()));
        for current in [R::Admin, R::Member, R::Bookkeeper, R::ReadOnly] {
            assert_eq!(check_last_owner(current, None, 1), Ok(()));
            assert_eq!(check_last_owner(current, Some(R::Admin), 0), Ok(()));
        }
    }

    #[test]
    fn roles_parse_or_name_the_role_field() {
        for role in ROLES {
            assert_eq!(parse_role(role.as_str()), Ok(role));
        }
        let error = FieldError {
            field: "role".into(),
            code: INVALID_ROLE,
            detail: None,
            message: "Role must be owner, admin, member, bookkeeper or readonly".into(),
        };
        assert_eq!(parse_role("king"), Err(error.clone()));
        assert_eq!(parse_role("Owner"), Err(error));
    }
}
