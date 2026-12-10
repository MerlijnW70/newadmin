# 006: Members and Invitations

## Overview
This job builds on 005, which is merged. What it can rely on:
- **Commands:** the `Command` trait, `CommandCtx` (`actor()`, `tenant()`, `conn()`), and `execute(db, actor, tenant, role, cmd)`. `execute` checks permissions and writes the append-only audit log.
- **Kernel:** `Permission::MembersManage` (owner and admin), `MembershipRole` (with `FromStr` and `as_str`), and `AppError` (`Validation`, `Conflict { code, message }`, `Denied { code }`, `NotFound`).
- **Auth:** `auth::Token` (random, hashed, redacted) and `auth::signup::normalize_email`.
- **API:** the extractors `CurrentUser` and `CurrentTenant`. `CurrentTenant` re-reads the membership on every request, so a removed member is locked out immediately.

This job adds team management: listing members, inviting by email through a one-time link token, changing roles and removing members. It also adds the safety rules a multi-user admin needs:
- an organization always keeps at least one owner;
- only owners can grant, change or remove the owner role.

No emails are sent yet. Inviting returns the link token once, and the person who invites passes it on. An email connector comes in a later job.

Ground rules, as before:
- Add only what is listed.
- No Rust file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No code comments.
- No product name outside `app.toml`.
- Every state change goes through `execute`. The one exception is accepting an invitation; see R6.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0005_invitations.sql
backend/crates/commands/src/command.rs
backend/crates/commands/src/execute.rs
backend/crates/commands/tests/commands.rs
backend/crates/members/Cargo.toml
backend/crates/members/src/lib.rs
backend/crates/members/src/rules.rs
backend/crates/members/src/list.rs
backend/crates/members/src/invite.rs
backend/crates/members/src/change.rs
backend/crates/members/src/accept.rs
backend/crates/members/tests/members.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/members.rs
backend/crates/api/tests/members_http.rs
```

```lightjob-gate
docker compose -f infra/docker-compose.yml up -d --wait
cargo fmt --manifest-path backend/Cargo.toml --all -- --check
cargo clippy --manifest-path backend/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml --workspace --locked
node tools/check-file-size.mjs
```

## Requirements

R1: Actor role in commands.
- `CommandCtx` gains `role() -> MembershipRole`, which holds the role that `execute` received. `execute` passes it in when it builds the context.
- No other change to the behaviour of `commands`.
- Existing tests in `commands/tests/commands.rs` may change only where this requires it.

R2: Migration `0005_invitations.sql`.
- **Table `invitations`:**
  - `id uuid PRIMARY KEY DEFAULT gen_random_uuid()`
  - `organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE`
  - `email citext NOT NULL CHECK (char_length(email::text) <= 254 AND position('@' in email::text) > 1)`
  - `role text NOT NULL CHECK (role IN ('owner','admin','member','bookkeeper','readonly'))`
  - `token_hash bytea NOT NULL UNIQUE`
  - `invited_by uuid NULL REFERENCES users(id) ON DELETE SET NULL`
  - `created_at timestamptz NOT NULL DEFAULT now()`
  - `expires_at timestamptz NOT NULL`
  - `accepted_at timestamptz NULL`
  - `revoked_at timestamptz NULL`
- **One pending invitation per email.** A partial unique index on `(organization_id, email)` `WHERE accepted_at IS NULL AND revoked_at IS NULL`.
- **Access for `app_tenant`.**
  - ENABLE and FORCE row-level security.
  - Add one tenant policy, `FOR ALL`, scoped with `USING` and `WITH CHECK` on `organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid`.
  - Grant `app_tenant` only `SELECT, INSERT, UPDATE`, with no DELETE. Invitations are revoked, never deleted.

R3: Rules (`members/src/rules.rs`). These are pure functions with unit tests.
- **`OWNER_ONLY`** is `AppError::Denied { code: "owner_only" }`.
- **`check_owner_rule(actor_role, target_current_role: Option<MembershipRole>, new_role: Option<MembershipRole>)`** returns `Err(OWNER_ONLY)` when the actor is not an owner and either the target is currently an owner or the new role is owner. Otherwise it returns `Ok`.
- **`LAST_OWNER`** (a `LazyLock<AppError>` static is fine, because the message is a `String`) is `AppError::Conflict { code: "last_owner", message: "An organization needs at least one owner" }`.
- **`INVITATION_TTL_DAYS = 7`.**

R4: Listing (`members/src/list.rs`). These are read functions, not commands. They take `&Db` and a `TenantId` and use `tenant_tx`.
- **`list_members`** returns `Vec<Member { user_id, email, display_name, role, joined_at }>`, ordered by `joined_at`.
- **`list_invitations`** returns the pending invitations only: not accepted, not revoked and not expired. They come as `Vec<Invitation { id, email, role, invited_by, created_at, expires_at }>`, newest first.
- **Timestamps** are RFC 3339 strings formatted in SQL, as in 005.
- **Serialization.** All types derive `Serialize`. `role` is serialized via `as_str()`.

R5: Commands. All four use `PERMISSION = MembersManage`.

**`members.invite`** (`invite.rs`), input `InviteMember { email, role: String }`:
- **Validation.** The email is normalized with `normalize_email`; an invalid one is a `Validation` error on field `email`. An unknown role is a `Validation` error on field `role`. Both errors are collected into one error.
- **Owner rule.** `check_owner_rule(ctx.role(), None, Some(role))`.
- **Conflicts.**
  - If the email belongs to an existing member of this tenant, return `Conflict { code: "already_member" }`.
  - If a pending invitation exists, return `Conflict { code: "invite_pending" }`. A unique violation on the partial index also maps to this.
- **Lazy expiry.** Before the pending check, close any expired pending invitations for this tenant and email by setting `revoked_at = now()`, in the same transaction. The partial unique index cannot include expiry, because `now()` is not allowed in an index predicate. Without this step, an expired invitation would block that email forever. "Pending" means the R4 definition everywhere: not accepted, not revoked, not expired.
- **Effect.** Generate an `auth::Token`, store only its hash, and set `expires_at = now() + 7 days`.
- **Output.** `{ invitation: Invitation, token: String }`, where `token` is the encoded token.
- **Audit.** Override `audit_input` so it records only `email` and `role`.

**`members.revoke_invite`**, input `RevokeInvitation { invitation_id }`:
- Sets `revoked_at = now()` on a pending invitation of this tenant.
- If there is no such pending invitation, return `NotFound`.
- Output `{}`.

**`members.change_role`** (`change.rs`), input `ChangeMemberRole { user_id, role: String }`:
- **Errors.** An unknown role is a `Validation` error on field `role`. If the target is not a member of this tenant, return `NotFound`.
- **Owner rule.** `check_owner_rule(ctx.role(), Some(current), Some(new))`.
- **Last owner.** Always lock the owner rows first, in a fixed order (`SELECT … WHERE organization_id = tenant AND role = 'owner' ORDER BY user_id FOR UPDATE`), and then the target row. Locking in this order prevents deadlocks when two owners demote each other at the same time. If an owner is being demoted and is the only one, return `LAST_OWNER`.
- **Output.** The updated `Member`. Setting the same role is a no-op and returns the `Member`.

**`members.remove`**, input `RemoveMember { user_id }`:
- If the target is not a member, return `NotFound`.
- **Owner rule.** `check_owner_rule(ctx.role(), Some(current), None)`.
- **Last owner.** Removing the last owner returns `LAST_OWNER`, using the same locking as above. Members may remove themselves, subject to the same rules.
- **Effect.** Deletes the membership row. The user account and its sessions stay. `CurrentTenant` rejects them from then on.
- Output `{}`.

R6: Accepting (`accept.rs`), `accept_invitation(db, user: UserId, token: &str) -> AppResult<Accepted { organization_id, name, slug, role }>`.
- **Why it differs.** The user is not a member yet, so this is not a tenant command. It uses `system_tx`, which ARCHITECTURE §14 allows for exactly this case. Lock the invitation row `FOR UPDATE`.
- **Invalid tokens.** A token that does not decode, or whose hash matches no invitation that is pending and unexpired, returns `NotFound`. One error covers all of these, so nothing leaks.
- **Email check.** The user's email must equal the invitation email, case-insensitively through citext. Otherwise return `Denied { code: "invite_email_mismatch" }`.
- **Already a member.** If the user is already a member, return `Conflict { code: "already_member" }`. The invitation stays pending.
- **Success.**
  - Insert the membership with the invitation's role and set `accepted_at = now()` in the same transaction.
  - Then write an audit row in a separate `tenant_tx` for that organization: actor the user, kind `human`, command `members.accept`, outcome `ok`, and input `{ "invitation_id": … }`. Use `commands::record`.
  - A failed audit write is logged at `error` level. It does not undo the acceptance.

R7: HTTP (`api/src/routes/members.rs`).

| Method and path | Extractor | Body | Success | Notes |
|---|---|---|---|---|
| `GET /api/v1/members` | `CurrentTenant` | | 200 `{"members":[…]}` | Any member may list. |
| `GET /api/v1/members/invitations` | `CurrentTenant` | | 200 `{"invitations":[…]}` | Requires `MembersManage` via `role_allows`, otherwise 403 `permission_denied`. |
| `POST /api/v1/members/invitations` | | `{email, role}` | 201 `{invitation, token}` | |
| `DELETE /api/v1/members/invitations/{id}` | | | 204 | |
| `PATCH /api/v1/members/{user_id}` | | `{role}` | 200 member | |
| `DELETE /api/v1/members/{user_id}` | | | 204 | |
| `POST /api/v1/invitations/accept` | `CurrentUser` | `{token}` | 200 accepted | Does not switch the active organization. |

- The four state-changing member routes run the R5 commands through `execute`, with a `Human` actor.
- All state-changing routes are covered by the existing CSRF middleware.
- A malformed UUID in a path returns 400 as the standard JSON error, or 404. The worker documents which one is chosen.

R8: Crate. A new crate `members` has the dependencies `kernel`, `db`, `commands`, `auth`, `sqlx`, `serde`, `serde_json` and `tracing`. Add it as a workspace member and path entry in the root `Cargo.toml`, and as an api dependency. Add no new external crates.

R9: Tests.
- `members/tests/members.rs` covers E1 to E8 against a `TestDb`.
- `api/tests/members_http.rs` covers E9 and E10.
- Unit tests in `rules.rs` cover the owner rule for every actor role.

## Edge cases

E1: An invitation whose `expires_at` has passed does not block a new invite to the same email: the old one is closed and the new invite succeeds. An owner invites `new@x.test` as `member`. The result has a 43-character token. The database stores a hash that differs from the token bytes. The audit `input` holds only `email` and `role`, with no token. A second invite to the same email returns `invite_pending`. Inviting an existing member's email returns `already_member`.
E2: An admin inviting someone as `owner` returns `owner_only`. An admin inviting a `bookkeeper` succeeds. A `member` inviting anyone returns `permission_denied`, through `execute`.
E3: Accepting with the right user gives a membership with the invited role and sets `accepted_at`. Accepting the same token again returns `NotFound`. A revoked invitation and an expired one, the latter set up by updating `expires_at` through `system_tx`, both return `NotFound`. A garbage token returns `NotFound`.
E4: Accepting while logged in as a user with a different email returns `invite_email_mismatch`, and no membership is created. A user who is already a member gets `already_member`.
E5: The only owner demoting themselves to `admin` gets `last_owner`. With two owners, one can demote the other. An admin changing an owner's role gets `owner_only`. An admin changing a `member` to `bookkeeper` succeeds. A non-member `user_id` returns `NotFound`.
E6: Removing the last owner returns `last_owner`. An admin removing a `member` succeeds, and the removed user then has no membership row. A member with `MembersManage`, here an admin, can remove themselves.
E7: Tenant isolation. Invitations and members of tenant B are invisible to tenant A's `list_*` functions. Revoking or changing B's invitation or member while running as A returns `NotFound`.
E8: Inside a `tenant_tx`, `DELETE FROM invitations` fails with a permission error.
E9: Full HTTP flow:
1. The owner registers and invites a second email, and gets 201 with a token.
2. The second user registers and posts the token to `/api/v1/invitations/accept`, and gets 200.
3. That user switches organization to the inviting organization and gets 200.
4. The owner's `GET /api/v1/members` lists both users.

E10: Over HTTP, after the owner removes the second user, that user's request to a `CurrentTenant` route (`GET /api/v1/members`) with their existing session returns 403. A `readonly` user's `POST /api/v1/members/invitations` returns 403 `permission_denied`. A state-changing call without `x-csrf-token` returns 403 `csrf_failed`.

## Deviations
None.
