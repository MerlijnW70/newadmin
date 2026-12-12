#![cfg(test)]

use std::time::Duration;

use auth::Token;
use commands::{Command, execute};
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use members::{
    Accepted, ChangeMemberRole, InviteMember, Invited, RemoveMember, RevokeInvitation,
    accept_invitation, list_invitations, list_members,
};
use serde_json::{Value, json};
use sqlx::types::Uuid;

struct World {
    test_db: TestDb,
    org: TenantId,
    owner: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let org = org(test_db.db(), "alpha").await;
        let mut w = World {
            test_db,
            org,
            owner: UserId::new(),
        };
        w.owner = w.member(w.org, "owner@x.test", R::Owner).await;
        w
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn user(&self, email: &str) -> UserId {
        let sql = "INSERT INTO users (email, display_name) VALUES ($1, $1) RETURNING id";
        let query = sqlx::query_scalar(sql).bind(email);
        UserId::from_uuid(query.fetch_one(self.db().pool()).await.unwrap())
    }

    async fn join(&self, org: TenantId, user: UserId, role: R) {
        let sql = "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, $3)";
        let query = sqlx::query(sql).bind(org.as_uuid()).bind(user.as_uuid());
        query
            .bind(role.as_str())
            .execute(self.db().pool())
            .await
            .unwrap();
    }

    async fn member(&self, org: TenantId, email: &str, role: R) -> UserId {
        let user = self.user(email).await;
        self.join(org, user, role).await;
        user
    }

    async fn run<C: Command>(&self, user: UserId, role: R, cmd: C) -> AppResult<C::Output> {
        self.run_in(self.org, user, role, cmd).await
    }

    async fn run_in<C: Command>(
        &self,
        org: TenantId,
        user: UserId,
        role: R,
        cmd: C,
    ) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, org, role, cmd).await
    }

    async fn invite(&self, email: &str, role: &str) -> AppResult<Invited> {
        self.run(self.owner, R::Owner, invite(email, role)).await
    }

    async fn role_of(&self, org: TenantId, user: UserId) -> Option<String> {
        let sql = "SELECT role FROM memberships WHERE organization_id = $1 AND user_id = $2";
        let query = sqlx::query_scalar(sql)
            .bind(org.as_uuid())
            .bind(user.as_uuid());
        query.fetch_optional(self.db().pool()).await.unwrap()
    }

    async fn system(&self, sql: &str) {
        let mut tx = self.db().system_tx().await.unwrap();
        sqlx::raw_sql(sql).execute(tx.conn()).await.unwrap();
        tx.commit().await.unwrap();
    }

    async fn audit(&self, command: &str) -> Vec<(Option<Uuid>, String, String, String)> {
        let sql = "SELECT actor_user_id, actor_kind, outcome, input::text FROM audit_log \
                   WHERE command = $1 ORDER BY id";
        let query = sqlx::query_as(sql).bind(command);
        query.fetch_all(self.db().pool()).await.unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

async fn org(db: &Db, slug: &str) -> TenantId {
    let sql = "INSERT INTO organizations (name, slug) VALUES (upper($1), $1) RETURNING id";
    let query = sqlx::query_scalar(sql).bind(slug);
    TenantId::from_uuid(query.fetch_one(db.pool()).await.unwrap())
}

fn invite(email: &str, role: &str) -> InviteMember {
    InviteMember {
        email: email.into(),
        role: role.into(),
    }
}

fn change(user: UserId, role: &str) -> ChangeMemberRole {
    ChangeMemberRole {
        user_id: user,
        role: role.into(),
    }
}

fn code<T>(result: AppResult<T>) -> Option<&'static str> {
    result.err().map(|error| error.code().as_str())
}

#[tokio::test]
async fn e1_owner_invites_once_and_only_the_hash_is_stored() {
    let w = World::new().await;
    let invited = w.invite(" New@X.test ", "member").await.unwrap();
    assert_eq!(invited.token.len(), 43);
    let invitation = &invited.invitation;
    assert_eq!(
        (invitation.email.as_str(), invitation.role),
        ("new@x.test", R::Member)
    );
    assert_eq!(invitation.invited_by, Some(w.owner));
    let sql = "SELECT token_hash, (expires_at - created_at = interval '7 days') \
               FROM invitations WHERE id = $1";
    let query = sqlx::query_as(sql).bind(invitation.id);
    let (hash, week): (Vec<u8>, bool) = query.fetch_one(w.db().pool()).await.unwrap();
    let token = Token::decode(&invited.token).unwrap();
    assert_ne!(hash, token.as_bytes().to_vec());
    assert_eq!(hash, token.hash().to_vec());
    assert!(week);
    let audit = w.audit("members.invite").await;
    let input: Value = serde_json::from_str(&audit[0].3).unwrap();
    assert_eq!(input, json!({ "email": " New@X.test ", "role": "member" }));
    assert!(!audit[0].3.contains(&invited.token));
    assert_eq!(
        code(w.invite("NEW@x.test", "admin").await),
        Some("invite_pending")
    );
    assert_eq!(
        code(w.invite("owner@X.test", "member").await),
        Some("already_member")
    );
    let names: Vec<String> = match w.invite("nope", "king").await {
        Err(AppError::Validation { fields }) => fields.into_iter().map(|f| f.field).collect(),
        _ => Vec::new(),
    };
    assert_eq!(names, ["email", "role"]);
    w.drop().await;
}

#[tokio::test]
async fn e1_a_racing_pending_invitation_maps_the_unique_violation() {
    let w = World::new().await;
    let mut blocker = w.db().system_tx().await.unwrap();
    let sql = "INSERT INTO invitations (organization_id, email, role, token_hash, expires_at) \
               VALUES ($1, 'race@x.test', 'member', '\\x01', now() + interval '1 day')";
    let query = sqlx::query(sql).bind(w.org.as_uuid());
    query.execute(blocker.conn()).await.unwrap();
    let release = async {
        let waiting = "SELECT count(*) FROM pg_stat_activity \
                       WHERE datname = current_database() AND wait_event_type = 'Lock'";
        for _ in 0..500 {
            let count: i64 = sqlx::query_scalar(waiting)
                .fetch_one(w.db().pool())
                .await
                .unwrap();
            if count > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        blocker.commit().await.unwrap();
    };
    let (result, ()) = tokio::join!(w.invite("race@x.test", "admin"), release);
    assert_eq!(code(result), Some("invite_pending"));
    w.drop().await;
}

#[tokio::test]
async fn e1_expired_invitations_are_retired_so_the_email_can_be_invited_again() {
    let w = World::new().await;
    let old = w.invite("again@x.test", "member").await.unwrap();
    w.system("UPDATE invitations SET expires_at = now() - interval '1 second'")
        .await;
    let new = w.invite("again@x.test", "admin").await.unwrap();
    let sql = "SELECT id, revoked_at IS NOT NULL FROM invitations ORDER BY created_at, id";
    let query = sqlx::query_as(sql);
    let rows: Vec<(Uuid, bool)> = query.fetch_all(w.db().pool()).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.contains(&(old.invitation.id, true)));
    assert!(rows.contains(&(new.invitation.id, false)));
    w.drop().await;
}

#[tokio::test]
async fn e2_admins_cannot_invite_owners_and_members_cannot_invite() {
    let w = World::new().await;
    let admin = w.member(w.org, "admin@x.test", R::Admin).await;
    let owner = w.run(admin, R::Admin, invite("boss@x.test", "owner")).await;
    assert_eq!(code(owner), Some("owner_only"));
    let invited = w
        .run(admin, R::Admin, invite("books@x.test", "bookkeeper"))
        .await;
    assert_eq!(invited.unwrap().invitation.role, R::Bookkeeper);
    let member = w.member(w.org, "member@x.test", R::Member).await;
    let denied = w.run(member, R::Member, invite("x@x.test", "member")).await;
    assert_eq!(code(denied), Some("permission_denied"));
    let invited = w.invite("boss@x.test", "owner").await.unwrap();
    assert_eq!(invited.invitation.role, R::Owner);
    w.drop().await;
}

#[tokio::test]
async fn e3_accepting_creates_the_membership_once_and_writes_an_audit_row() {
    let w = World::new().await;
    let invited = w.invite("new@x.test", "bookkeeper").await.unwrap();
    let user = w.user("NEW@X.TEST").await;
    let accepted = accept_invitation(w.db(), user, &invited.token)
        .await
        .unwrap();
    let expected = Accepted {
        organization_id: w.org,
        name: "ALPHA".into(),
        slug: "alpha".into(),
        role: R::Bookkeeper,
    };
    assert_eq!(accepted, expected);
    assert_eq!(w.role_of(w.org, user).await.as_deref(), Some("bookkeeper"));
    let sql = "SELECT accepted_at IS NOT NULL FROM invitations WHERE id = $1";
    let query = sqlx::query_scalar::<_, bool>(sql).bind(invited.invitation.id);
    assert!(query.fetch_one(w.db().pool()).await.unwrap());
    let audit = w.audit("members.accept").await;
    let input: Value = serde_json::from_str(&audit[0].3).unwrap();
    assert_eq!(input, json!({ "invitation_id": invited.invitation.id }));
    assert_eq!(audit.len(), 1);
    assert_eq!(
        (audit[0].0, audit[0].1.as_str()),
        (Some(user.as_uuid()), "human")
    );
    assert_eq!(audit[0].2, "ok");
    let again = accept_invitation(w.db(), user, &invited.token).await;
    assert_eq!(again, Err(AppError::NotFound));
    assert!(list_invitations(w.db(), w.org).await.unwrap().is_empty());
    w.drop().await;
}

#[tokio::test]
async fn e3_revoked_expired_and_garbage_tokens_are_not_found() {
    let w = World::new().await;
    let user = w.user("late@x.test").await;
    let revoked = w.invite("late@x.test", "member").await.unwrap();
    let revoke = RevokeInvitation {
        invitation_id: revoked.invitation.id,
    };
    w.run(w.owner, R::Owner, revoke.clone()).await.unwrap();
    assert_eq!(
        w.run(w.owner, R::Owner, revoke).await,
        Err(AppError::NotFound)
    );
    let result = accept_invitation(w.db(), user, &revoked.token).await;
    assert_eq!(result, Err(AppError::NotFound));
    let expired = w.invite("late@x.test", "member").await.unwrap();
    w.system("UPDATE invitations SET expires_at = now() - interval '1 second'")
        .await;
    let result = accept_invitation(w.db(), user, &expired.token).await;
    assert_eq!(result, Err(AppError::NotFound));
    let revoke = RevokeInvitation {
        invitation_id: expired.invitation.id,
    };
    assert_eq!(
        w.run(w.owner, R::Owner, revoke).await,
        Err(AppError::NotFound)
    );
    for garbage in ["", "garbage", &Token::generate().encode()] {
        let result = accept_invitation(w.db(), user, garbage).await;
        assert_eq!(result, Err(AppError::NotFound));
    }
    assert_eq!(w.role_of(w.org, user).await, None);
    w.drop().await;
}

#[tokio::test]
async fn e3_a_failed_audit_write_does_not_undo_the_acceptance() {
    let w = World::new().await;
    let invited = w.invite("new@x.test", "member").await.unwrap();
    let user = w.user("new@x.test").await;
    w.system("REVOKE INSERT ON audit_log FROM app_tenant").await;
    let accepted = accept_invitation(w.db(), user, &invited.token)
        .await
        .unwrap();
    assert_eq!(accepted.role, R::Member);
    assert_eq!(w.role_of(w.org, user).await.as_deref(), Some("member"));
    assert!(w.audit("members.accept").await.is_empty());
    w.drop().await;
}

#[tokio::test]
async fn e4_wrong_email_and_existing_members_cannot_accept() {
    let w = World::new().await;
    let invited = w.invite("new@x.test", "admin").await.unwrap();
    let stranger = w.user("other@x.test").await;
    let result = accept_invitation(w.db(), stranger, &invited.token).await;
    assert_eq!(code(result), Some("invite_email_mismatch"));
    assert_eq!(w.role_of(w.org, stranger).await, None);
    let user = w.user("new@x.test").await;
    w.join(w.org, user, R::ReadOnly).await;
    let result = accept_invitation(w.db(), user, &invited.token).await;
    assert_eq!(code(result), Some("already_member"));
    assert_eq!(w.role_of(w.org, user).await.as_deref(), Some("readonly"));
    let pending = list_invitations(w.db(), w.org).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, invited.invitation.id);
    w.drop().await;
}

#[tokio::test]
async fn e5_role_changes_keep_an_owner_and_respect_the_owner_rule() {
    let w = World::new().await;
    let last = w.run(w.owner, R::Owner, change(w.owner, "admin")).await;
    assert_eq!(code(last), Some("last_owner"));
    let second = w.member(w.org, "second@x.test", R::Owner).await;
    let demoted = w
        .run(w.owner, R::Owner, change(second, "admin"))
        .await
        .unwrap();
    assert_eq!((demoted.user_id, demoted.role), (second, R::Admin));
    assert_eq!(demoted.email, "second@x.test");
    let denied = w.run(second, R::Admin, change(w.owner, "member")).await;
    assert_eq!(code(denied), Some("owner_only"));
    let promote = w.run(second, R::Admin, change(second, "owner")).await;
    assert_eq!(code(promote), Some("owner_only"));
    let member = w.member(w.org, "member@x.test", R::Member).await;
    let changed = w.run(second, R::Admin, change(member, "bookkeeper")).await;
    assert_eq!(changed.unwrap().role, R::Bookkeeper);
    assert_eq!(
        w.role_of(w.org, member).await.as_deref(),
        Some("bookkeeper")
    );
    let same = w
        .run(w.owner, R::Owner, change(w.owner, "owner"))
        .await
        .unwrap();
    assert_eq!((same.user_id, same.role), (w.owner, R::Owner));
    let stranger = w.user("stranger@x.test").await;
    let missing = w.run(w.owner, R::Owner, change(stranger, "member")).await;
    assert_eq!(missing, Err(AppError::NotFound));
    let invalid = w.run(w.owner, R::Owner, change(member, "king")).await;
    assert_eq!(code(invalid), Some("validation_failed"));
    assert_eq!(w.role_of(w.org, w.owner).await.as_deref(), Some("owner"));
    w.drop().await;
}

#[tokio::test]
async fn e5_two_owners_demoting_each_other_at_once_leave_one_owner() {
    let w = World::new().await;
    let second = w.member(w.org, "second@x.test", R::Owner).await;
    let (first, other) = tokio::join!(
        w.run(w.owner, R::Owner, change(second, "admin")),
        w.run(second, R::Owner, change(w.owner, "admin")),
    );
    let mut codes = [code(first), code(other)];
    codes.sort();
    assert_eq!(codes, [None, Some("last_owner")]);
    let sql = "SELECT count(*) FROM memberships WHERE role = 'owner'";
    let owners: i64 = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(owners, 1);
    w.drop().await;
}

#[tokio::test]
async fn e6_removal_keeps_an_owner_and_admins_may_leave() {
    let w = World::new().await;
    let remove = |user| RemoveMember { user_id: user };
    let last = w.run(w.owner, R::Owner, remove(w.owner)).await;
    assert_eq!(code(last), Some("last_owner"));
    let admin = w.member(w.org, "admin@x.test", R::Admin).await;
    let denied = w.run(admin, R::Admin, remove(w.owner)).await;
    assert_eq!(code(denied), Some("owner_only"));
    let member = w.member(w.org, "member@x.test", R::Member).await;
    w.run(admin, R::Admin, remove(member)).await.unwrap();
    assert_eq!(w.role_of(w.org, member).await, None);
    let users = "SELECT count(*) FROM users WHERE id = $1";
    let query = sqlx::query_scalar::<_, i64>(users).bind(member.as_uuid());
    assert_eq!(query.fetch_one(w.db().pool()).await.unwrap(), 1i64);
    let again = w.run(admin, R::Admin, remove(member)).await;
    assert_eq!(again, Err(AppError::NotFound));
    w.run(admin, R::Admin, remove(admin)).await.unwrap();
    assert_eq!(w.role_of(w.org, admin).await, None);
    let second = w.member(w.org, "second@x.test", R::Owner).await;
    w.run(w.owner, R::Owner, remove(second)).await.unwrap();
    assert_eq!(w.role_of(w.org, w.owner).await.as_deref(), Some("owner"));
    w.drop().await;
}

#[tokio::test]
async fn e7_tenants_see_and_touch_only_their_own_members_and_invitations() {
    let w = World::new().await;
    let beta = org(w.db(), "beta").await;
    let boss = w.member(beta, "boss@y.test", R::Owner).await;
    let worker = w.member(beta, "worker@y.test", R::Member).await;
    let theirs = w
        .run_in(beta, boss, R::Owner, invite("hire@y.test", "member"))
        .await;
    let theirs = theirs.unwrap().invitation;
    let ours = w.invite("hire@x.test", "admin").await.unwrap().invitation;
    let invitations = list_invitations(w.db(), w.org).await.unwrap();
    assert_eq!(invitations, vec![ours]);
    let members = list_members(w.db(), w.org).await.unwrap();
    let ids: Vec<UserId> = members.iter().map(|m| m.user_id).collect();
    assert_eq!(ids, [w.owner]);
    let revoke = RevokeInvitation {
        invitation_id: theirs.id,
    };
    assert_eq!(
        w.run(w.owner, R::Owner, revoke).await,
        Err(AppError::NotFound)
    );
    let moved = w.run(w.owner, R::Owner, change(worker, "admin")).await;
    assert_eq!(moved, Err(AppError::NotFound));
    let removed = w
        .run(w.owner, R::Owner, RemoveMember { user_id: worker })
        .await;
    assert_eq!(removed, Err(AppError::NotFound));
    assert_eq!(w.role_of(beta, worker).await.as_deref(), Some("member"));
    assert_eq!(list_invitations(w.db(), beta).await.unwrap(), vec![theirs]);
    w.drop().await;
}

#[tokio::test]
async fn lists_are_ordered_and_hide_closed_invitations() {
    let w = World::new().await;
    let second = w.member(w.org, "second@x.test", R::ReadOnly).await;
    let members = list_members(w.db(), w.org).await.unwrap();
    let rows: Vec<(UserId, R)> = members.iter().map(|m| (m.user_id, m.role)).collect();
    assert_eq!(rows, [(w.owner, R::Owner), (second, R::ReadOnly)]);
    assert_eq!(members[1].display_name, "second@x.test");
    assert!(members[0].joined_at.ends_with('Z') && members[0].joined_at.len() == 27);
    let first = w.invite("a@x.test", "member").await.unwrap().invitation;
    let last = w.invite("b@x.test", "member").await.unwrap().invitation;
    let closed = w.invite("c@x.test", "member").await.unwrap().invitation;
    let revoke = RevokeInvitation {
        invitation_id: closed.id,
    };
    w.run(w.owner, R::Owner, revoke).await.unwrap();
    let pending = list_invitations(w.db(), w.org).await.unwrap();
    assert_eq!(pending, vec![last, first]);
    w.drop().await;
}

#[tokio::test]
async fn e8_tenants_cannot_delete_invitations() {
    let w = World::new().await;
    w.invite("new@x.test", "member").await.unwrap();
    let mut tx = w.db().tenant_tx(w.org).await.unwrap();
    let error = sqlx::query("DELETE FROM invitations")
        .execute(tx.conn())
        .await
        .unwrap_err();
    let code = error.as_database_error().and_then(|e| e.code());
    assert_eq!(code.as_deref(), Some("42501"), "{error}");
    tx.rollback().await.unwrap();
    let count = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM invitations");
    assert_eq!(count.fetch_one(w.db().pool()).await.unwrap(), 1i64);
    w.drop().await;
}
