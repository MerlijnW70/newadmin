use crate::{MembershipRole, UserId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Permission {
    OrgManage,
    MembersManage,
    ClientsRead,
    ClientsWrite,
    DocumentsRead,
    DocumentsWrite,
    InvoicesIssue,
    AuditRead,
    AccountSelf,
}

impl Permission {
    pub fn as_str(&self) -> &'static str {
        match self {
            Permission::OrgManage => "org_manage",
            Permission::MembersManage => "members_manage",
            Permission::ClientsRead => "clients_read",
            Permission::ClientsWrite => "clients_write",
            Permission::DocumentsRead => "documents_read",
            Permission::DocumentsWrite => "documents_write",
            Permission::InvoicesIssue => "invoices_issue",
            Permission::AuditRead => "audit_read",
            Permission::AccountSelf => "account_self",
        }
    }
}

pub fn role_allows(role: MembershipRole, permission: Permission) -> bool {
    use MembershipRole as R;
    use Permission as P;
    match (role, permission) {
        (_, P::AccountSelf) => true,
        (
            R::Owner,
            P::OrgManage
            | P::MembersManage
            | P::ClientsRead
            | P::ClientsWrite
            | P::DocumentsRead
            | P::DocumentsWrite
            | P::InvoicesIssue
            | P::AuditRead,
        ) => true,
        (
            R::Admin,
            P::OrgManage
            | P::MembersManage
            | P::ClientsRead
            | P::ClientsWrite
            | P::DocumentsRead
            | P::DocumentsWrite
            | P::InvoicesIssue
            | P::AuditRead,
        ) => true,
        (R::Member, P::ClientsRead | P::ClientsWrite | P::DocumentsRead | P::DocumentsWrite) => {
            true
        }
        (R::Member, P::OrgManage | P::MembersManage | P::InvoicesIssue | P::AuditRead) => false,
        (R::Bookkeeper, P::ClientsRead | P::DocumentsRead | P::InvoicesIssue | P::AuditRead) => {
            true
        }
        (R::Bookkeeper, P::OrgManage | P::MembersManage | P::ClientsWrite | P::DocumentsWrite) => {
            false
        }
        (R::ReadOnly, P::ClientsRead | P::DocumentsRead) => true,
        (
            R::ReadOnly,
            P::OrgManage
            | P::MembersManage
            | P::ClientsWrite
            | P::DocumentsWrite
            | P::InvoicesIssue
            | P::AuditRead,
        ) => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActorKind {
    Human,
    Ai,
    Agent,
}

impl ActorKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ActorKind::Human => "human",
            ActorKind::Ai => "ai",
            ActorKind::Agent => "agent",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Actor {
    pub user_id: UserId,
    pub kind: ActorKind,
}

impl Actor {
    pub fn human(user_id: UserId) -> Actor {
        Actor {
            user_id,
            kind: ActorKind::Human,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERMISSIONS: [(Permission, &str); 9] = [
        (Permission::OrgManage, "org_manage"),
        (Permission::MembersManage, "members_manage"),
        (Permission::ClientsRead, "clients_read"),
        (Permission::ClientsWrite, "clients_write"),
        (Permission::DocumentsRead, "documents_read"),
        (Permission::DocumentsWrite, "documents_write"),
        (Permission::InvoicesIssue, "invoices_issue"),
        (Permission::AuditRead, "audit_read"),
        (Permission::AccountSelf, "account_self"),
    ];

    fn expected(role: MembershipRole) -> [bool; 9] {
        match role {
            MembershipRole::Owner => [true; 9],
            MembershipRole::Admin => [true; 9],
            MembershipRole::Member => [false, false, true, true, true, true, false, false, true],
            MembershipRole::Bookkeeper => {
                [false, false, true, false, true, false, true, true, true]
            }
            MembershipRole::ReadOnly => {
                [false, false, true, false, true, false, false, false, true]
            }
        }
    }

    const ROLES: [MembershipRole; 5] = [
        MembershipRole::Owner,
        MembershipRole::Admin,
        MembershipRole::Member,
        MembershipRole::Bookkeeper,
        MembershipRole::ReadOnly,
    ];

    #[test]
    fn permissions_have_snake_case_names() {
        for (permission, name) in PERMISSIONS {
            assert_eq!(permission.as_str(), name);
        }
    }

    #[test]
    fn role_matrix_covers_all_forty_five_cells() {
        let mut cells = 0;
        for role in ROLES {
            let allowed = expected(role);
            for (index, (permission, _)) in PERMISSIONS.iter().enumerate() {
                assert_eq!(
                    role_allows(role, *permission),
                    allowed[index],
                    "{role:?} {permission:?}"
                );
                cells += 1;
            }
        }
        assert_eq!(cells, 45);
    }

    #[test]
    fn actor_kinds_have_their_strings() {
        assert_eq!(ActorKind::Human.as_str(), "human");
        assert_eq!(ActorKind::Ai.as_str(), "ai");
        assert_eq!(ActorKind::Agent.as_str(), "agent");
    }

    #[test]
    fn actor_carries_user_and_kind() {
        let user_id = UserId::new();
        let actor = Actor {
            user_id,
            kind: ActorKind::Ai,
        };
        let copy = actor;
        assert_eq!(copy.user_id, user_id);
        assert_eq!(copy.kind, ActorKind::Ai);
    }
}
