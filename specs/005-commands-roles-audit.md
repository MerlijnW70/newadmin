# 005: Commands, Role Permissions and an Append-Only Audit Log

## Overview
This job builds on 004b (merged). The pieces it relies on:
- `CurrentTenant { user_id, tenant, role }` extractor
- `Db::tenant_tx` and `Db::system_tx`
- `MembershipRole` with five roles
- `AppError`, which includes `Denied { code }`
- auth endpoints under `/api/v1/auth`

Every state-changing action in the product will be a **command**. A command is typed and has a name and a required permission. The UI, the AI agent and integrations all run the same commands, through **one executor**. The executor:
1. checks the actor's role against the command's permission;
2. runs the command inside a tenant transaction;
3. writes an **append-only audit entry**, recording whether the actor was a human or the AI.

This job adds that machinery and **one real command**, renaming the organization, to prove it end to end.

Ground rules, as before:
- Add only what is listed.
- No Rust file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No code comments.
- No product name outside `app.toml`.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0004_audit.sql
backend/crates/kernel/src/lib.rs
backend/crates/kernel/src/permissions.rs
backend/crates/commands/Cargo.toml
backend/crates/commands/src/lib.rs
backend/crates/commands/src/command.rs
backend/crates/commands/src/execute.rs
backend/crates/commands/src/audit.rs
backend/crates/commands/tests/commands.rs
backend/crates/org/Cargo.toml
backend/crates/org/src/lib.rs
backend/crates/org/src/rename.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/organization.rs
backend/crates/api/src/routes/audit.rs
backend/crates/api/tests/commands_http.rs
```

```lightjob-gate
docker compose -f infra/docker-compose.yml up -d --wait
cargo fmt --manifest-path backend/Cargo.toml --all -- --check
cargo clippy --manifest-path backend/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml --workspace --locked
node tools/check-file-size.mjs
```

## Requirements

R1: Permissions (`kernel/src/permissions.rs`).
- **Permissions.** `enum Permission` has these variants: `OrgManage`, `MembersManage`, `ClientsRead`, `ClientsWrite`, `DocumentsRead`, `DocumentsWrite`, `InvoicesIssue`, `AuditRead`. It has `as_str()` giving snake_case names such as `"org_manage"`.
- **Role check.** `fn role_allows(role: MembershipRole, permission: Permission) -> bool` follows this exact matrix:
  - `owner`: all permissions.
  - `admin`: all permissions. Admins are equal to owners for now, but they get their own match arm so they can diverge later.
  - `member`: `ClientsRead`, `ClientsWrite`, `DocumentsRead`, `DocumentsWrite`.
  - `bookkeeper`: `ClientsRead`, `DocumentsRead`, `InvoicesIssue`, `AuditRead`.
  - `readonly`: `ClientsRead`, `DocumentsRead`.
- **Exhaustive matching.** The match is exhaustive over both enums, with no wildcard arms, so adding a role or a permission forces a decision.

R2: Actor.
- `kernel` gains `enum ActorKind { Human, Ai }` with `as_str()` returning `"human"` or `"ai"`.
- It also gains `struct Actor { user_id: UserId, kind: ActorKind }`. Put both in `permissions.rs`.

R3: Migration `0004_audit.sql`.
- **Table `audit_log`:**
  - `id bigserial PRIMARY KEY`
  - `organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE`
  - `actor_user_id uuid NULL REFERENCES users(id) ON DELETE SET NULL`
  - `actor_kind text NOT NULL CHECK (actor_kind IN ('human','ai'))`
  - `command text NOT NULL`
  - `outcome text NOT NULL CHECK (outcome IN ('ok','denied','error'))`
  - `error_code text NULL`
  - `input jsonb NOT NULL`
  - `created_at timestamptz NOT NULL DEFAULT now()`
  - Index on `(organization_id, created_at DESC)`.
- **Access.**
  - ENABLE and FORCE RLS, with tenant policies following the 0002 pattern: SELECT and INSERT only, both scoped to `organization_id = <tenant>`.
  - Grant `app_tenant` only `SELECT, INSERT` on `audit_log`, plus `USAGE` on its sequence.
  - No UPDATE or DELETE grant and no UPDATE or DELETE policy, so the log is append-only for tenants.

R4: The Command trait (`commands/src/command.rs`).

```rust
pub trait Command: Serialize + Send {
    const NAME: &'static str;
    const PERMISSION: Permission;
    type Output: Serialize + Send;
    fn audit_input(&self) -> serde_json::Value;
    fn run(self, ctx: &mut CommandCtx<'_>) -> impl Future<Output = AppResult<Self::Output>> + Send;
}
```

- `CommandCtx` exposes `actor()`, `tenant()` and `conn()`. `conn()` returns the `&mut PgConnection` of the open `TenantTx`.
- `audit_input` has a default body that serializes `self` and falls back to an empty JSON object on failure. Write it without `unwrap`. Use `unwrap_or_else` or a `match`, so the clippy lints still pass.
- Commands can override `audit_input` to leave out secrets.

R5: Executor (`commands/src/execute.rs`).
- **Signature.** `execute<C: Command>(db, actor: Actor, tenant: TenantId, role: MembershipRole, cmd: C) -> AppResult<C::Output>`.
- **Permission denied.** If `role_allows(role, C::PERMISSION)` is false:
  - write an audit row with outcome `denied` in its own `tenant_tx`;
  - return `AppError::Denied { code: "permission_denied" }`.
- **Otherwise:**
  1. open a `tenant_tx`;
  2. capture `audit_input()` before running;
  3. run the command.
- **On `Ok`:** insert an audit row with outcome `ok` in the **same** transaction, then commit.
- **On `Err(e)`:**
  - roll back;
  - write an audit row with outcome `error` and `error_code = e.code()` in a fresh `tenant_tx`;
  - return `e`.
  - If writing that audit row fails, log the failure at `error` level and still return the original error.
- **Audit helpers.** Writing and listing audit rows live in `audit.rs`:
  - `record(conn, ...)`;
  - `list_recent(db, tenant, limit) -> Vec<AuditEntry>`, with `limit` clamped to 1..=200 and newest first;
  - `AuditEntry` is `Serialize` with these fields: `id`, `actor_user_id`, `actor_kind`, `command`, `outcome`, `error_code`, `input`, and `created_at` as an RFC 3339 string. Format it in SQL with `to_char` or `::text`, so no time crate is needed.

R6: First real command (`org` crate).
- **The command.** `org::RenameOrganization { name: String }`:
  - `NAME = "org.rename"`;
  - `PERMISSION = OrgManage`;
  - `Output = { id, name, slug }`.
- **Validation.** The name is trimmed and must be 1 to 120 characters. Otherwise return `AppError::Validation` with field `name`.
- **Effect.** It updates `organizations.name` for `ctx.tenant()` through the RLS-protected connection. The slug does not change.

R7: HTTP.
- **`PATCH /api/v1/organization`**, body `{name}`:
  - uses `CurrentTenant`;
  - runs `execute` with `Actor { user_id, kind: Human }`;
  - returns 200 with the output.
  - The CSRF middleware from 004b already covers it.
- **`GET /api/v1/audit?limit=N`**:
  - uses `CurrentTenant`;
  - requires `AuditRead`, checked with `role_allows`, otherwise 403 `permission_denied`;
  - returns 200 `{"entries":[...]}`.
  - This is a read endpoint, not a command.

R8: Dependencies.
- `commands` uses only existing workspace dependencies: `kernel`, `db`, `sqlx`, `serde`, `serde_json`, `tracing`, `tokio`.
- `org` uses `kernel`, `db`, `commands`, `sqlx` and `serde`.
- Add `commands` and `org` as workspace members and path entries in the root `Cargo.toml`.

R9: Tests.
- `commands/tests/commands.rs` covers E1–E6, using test-only commands defined in the test file.
- `api/tests/commands_http.rs` covers E7–E9.
- Unit tests in `permissions.rs` cover the full 5×8 matrix.

## Edge cases

E1: A `readonly` actor executing a command that needs `ClientsWrite` gets `Denied { code: "permission_denied" }`. Exactly one audit row exists afterwards, with outcome `denied` and the command name. The command's side effect did not happen.
E2: An allowed command that inserts a row and returns `Ok` leaves both its row and one `ok` audit row. A command whose `run` inserts a row and then returns `Err(Conflict{..})` leaves neither of its rows, because of the rollback, and exactly one `error` audit row with `error_code = "conflict"`.
E3: A command with an overridden `audit_input` that drops a `secret` field produces an audit row whose `input` contains no `secret`.
E4: Running as tenant A with the executor cannot read or modify tenant B's organization. Under RLS, `RenameOrganization` executed for A changes only A.
E5: Inside a `tenant_tx`, both `UPDATE audit_log …` and `DELETE FROM audit_log …` fail with a permission error.
E6: `ActorKind::Ai` is stored as `actor_kind = 'ai'`.
E7: `PATCH /api/v1/organization` as owner, with CSRF, returns 200 with the new name. `GET /api/v1/auth/session` then shows that name. Without the CSRF header it returns 403 `csrf_failed`, and no audit row is written for that request.
E8: A `readonly` member sending `PATCH /api/v1/organization` gets 403 `permission_denied`. An empty name gets 422 with field `name`. Set up the membership through `system_tx`.
E9: `GET /api/v1/audit` as owner lists the rename with outcome `ok` and `actor_kind` `"human"`, newest first. As a `member` it returns 403 `permission_denied`. `limit=1000` is clamped to 200, so it does not error.

## Deviations
None.
