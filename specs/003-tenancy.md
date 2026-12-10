# 003: Tenancy: Organizations, Users, Memberships, Row-Level Security

## Overview
This job adds multi-tenancy to the database layer. It builds on 002 (merged): `db::Db` with `connect`, `pool`, `ping` and `migrate`; `DbError` and its mapping to `AppError`; `TestDb` (feature `testing`); and migration `0001_init.sql` (citext, pgcrypto).

Every business row will belong to one **organization** (the tenant). PostgreSQL Row-Level Security (RLS) must make cross-tenant access impossible, even when a query forgets a `WHERE` clause.

This job covers **only** the schema, the RLS policies, typed IDs and the transaction helpers. There are no HTTP endpoints and no auth: auth comes in 004.

Ground rules (as in 001 and 002):
- Add only what is listed.
- No Rust file longer than 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No product name outside `app.toml`.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0002_tenancy.sql
backend/crates/kernel/Cargo.toml
backend/crates/kernel/src/lib.rs
backend/crates/kernel/src/ids.rs
backend/crates/db/Cargo.toml
backend/crates/db/src/lib.rs
backend/crates/db/src/tenant.rs
backend/crates/db/tests/tenancy.rs
backend/crates/db/tests/db.rs
```

```lightjob-gate
docker compose -f infra/docker-compose.yml up -d --wait
cargo fmt --manifest-path backend/Cargo.toml --all -- --check
cargo clippy --manifest-path backend/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml --workspace --locked
node tools/check-file-size.mjs
```

## Requirements

R1: Typed IDs in kernel.
- `kernel::ids` defines `TenantId`, `UserId` and `MembershipRole`.
- `TenantId` and `UserId` are `Copy` newtypes around `uuid::Uuid`. Each provides `new()` (UUID v4), `from_uuid`, `as_uuid` and `Display`, and derives `serde` `Serialize` and `Deserialize` as a transparent string.
- `MembershipRole` is an enum with the variants `Owner`, `Admin`, `Member`, `Bookkeeper` and `ReadOnly`.
  - `as_str()` returns `"owner"`, `"admin"`, `"member"`, `"bookkeeper"` and `"readonly"`.
  - `FromStr` parses those strings and returns `AppError::BadRequest { code: "invalid_role", .. }` for anything else.
- kernel may now depend on `uuid` (features `v4` and `serde`) and `serde`. No other new dependencies.

R2: Migration `0002_tenancy.sql`.
- **Tables:**
  - `organizations`: `id uuid PK DEFAULT gen_random_uuid()`, `name text NOT NULL` with a CHECK that the length is between 1 and 120, `slug citext NOT NULL UNIQUE` with a CHECK `slug ~ '^[a-z0-9][a-z0-9-]{1,62}$'`, and `created_at timestamptz NOT NULL DEFAULT now()`.
  - `users`: `id uuid PK DEFAULT gen_random_uuid()`, `email citext NOT NULL UNIQUE` with a CHECK that the length is at most 254 and that it contains `@`, `display_name text NOT NULL` with a CHECK that the length is between 1 and 120, `created_at timestamptz NOT NULL DEFAULT now()`, and `disabled_at timestamptz NULL`.
  - `memberships`: `organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE`, `user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE`, `role text NOT NULL` with a CHECK that it is one of the 5 R1 strings, `created_at timestamptz NOT NULL DEFAULT now()`, `PRIMARY KEY (organization_id, user_id)`, and an index on `user_id`.
- **The `app_tenant` role.** Create a NOLOGIN role `app_tenant` without BYPASSRLS, only if it does not exist. Roles are cluster-wide, so use a `DO $$ … IF NOT EXISTS (SELECT 1 FROM pg_roles …) $$` block. Grant `app_tenant` USAGE on schema `public` and `SELECT, INSERT, UPDATE, DELETE` on the three tables.
- **Row-Level Security.** `ENABLE` and `FORCE ROW LEVEL SECURITY` on all three tables. Every policy reads `current_setting('app.tenant_id', true)::uuid`. When that setting is unset or empty, the result is NULL and no rows match (fail closed); cast safely with `NULLIF(current_setting('app.tenant_id', true), '')::uuid`.
  - `organizations`: USING and WITH CHECK `id = <tenant>`.
  - `memberships`: USING and WITH CHECK `organization_id = <tenant>`.
  - `users`: USING `EXISTS (SELECT 1 FROM memberships m WHERE m.user_id = users.id AND m.organization_id = <tenant>)`. A tenant session may SELECT and UPDATE only the users of its own organization. There is no INSERT or DELETE policy for `app_tenant` on `users`, because users are created by the system path (R4).

R3: Tenant transactions (`db/src/tenant.rs`).
- **Starting one.** `Db::tenant_tx(&self, tenant: TenantId) -> Result<TenantTx<'_>, DbError>` starts a transaction and then, in this order:
  1. `SET LOCAL ROLE app_tenant`
  2. `SELECT set_config('app.tenant_id', $1, true)` with the tenant UUID as a bound parameter, never string-formatted SQL.
- **Using one.** `TenantTx` wraps `sqlx::Transaction<'_, Postgres>`. It exposes `tenant()`, `conn()` (returning `&mut PgConnection` for queries), `commit()` and `rollback()`.
- **Dropping one.** Dropping it without committing rolls back.
- **Lifetime of the settings.** Both settings are transaction-local, so a pooled connection never leaks a tenant into the next use.

R4: System transactions.
- `Db::system_tx(&self) -> Result<SystemTx<'_>, DbError>` starts a plain transaction as the connection role. This path bypasses RLS, because the dev role is a superuser.
- `SystemTx` exposes `conn()`, `commit()` and `rollback()`.
- No code comment is added: the repo rules forbid comments. The rule that `system_tx` is only for cross-tenant system operations, never reachable from a user-input handler without explicit authorization, lives in `docs/ARCHITECTURE.md`.
- No business functions are added in this job.

R5: Tests (`db/tests/tenancy.rs`).
- The tests use `TestDb` and cover E1–E8.
- Setup data is inserted through `system_tx`.
- Every test drops its database at the end.
- In `db/tests/db.rs`, only the `_sqlx_migrations` count assertion in the idempotency test may change. It should compare against the number of `.sql` files in `backend/migrations`, counted at test time, so that future migrations do not break it.

## Edge cases

E1: Two organizations A and B, with users a1 (member of A) and b1 (member of B), are created through `system_tx`. In `tenant_tx(A)`, `SELECT * FROM organizations` returns only A, `memberships` returns only A's rows, and `users` returns only a1.
E2: In `tenant_tx(A)`, `SELECT * FROM organizations WHERE id = <B>` returns 0 rows. `UPDATE organizations SET name='x' WHERE id = <B>` affects 0 rows.
E3: In `tenant_tx(A)`, inserting a membership with `organization_id = <B>` fails (the RLS WITH CHECK violation), and B's memberships are unchanged.
E4: In `tenant_tx(A)`, `INSERT INTO users …` fails, because there is no insert policy.
E5: Fail closed. A transaction that runs `SET LOCAL ROLE app_tenant` without setting `app.tenant_id` sees 0 rows in all three tables.
E6: No leak through the pool. After a committed `tenant_tx(A)`, a plain query on a fresh `pool()` connection reports `current_setting('app.tenant_id', true)` as NULL or empty, and `current_user` is not `app_tenant`. Use a pool with `max_connections = 1` so the same connection is reused.
E7: Dropping a `TenantTx` without committing rolls its insert back.
E8: Constraints. A duplicate organization slug or user email (compared case-insensitively through citext) maps to `AppError::Conflict` through `DbError`. An invalid role string is rejected by the CHECK constraint.

## Deviations
None.
