# 002: Database: Local Postgres, `db` Crate, Migrations, Readiness

## Overview
This job adds PostgreSQL to the backend. It builds on 001 (merged): the crates `kernel`, `config`, `api` and `server`, and the `AppState { identity, settings, started_at }` in `backend/crates/api/src/lib.rs`.

The job covers only the database plumbing. No business tables are created (tenancy comes in 003).

A native Postgres service already listens on port 5432 on the dev machine, so the local container uses host port **55432**.

The ground rules from 001 still apply:
- add only what is listed below;
- no Rust file longer than 500 lines;
- no `unwrap`, `expect` or `panic` outside tests;
- no product name outside `app.toml`.

```lightjob-scope
infra/docker-compose.yml
.env.example
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0001_init.sql
backend/crates/kernel/src/error.rs
backend/crates/config/src/settings.rs
backend/crates/config/src/lib.rs
backend/crates/db/Cargo.toml
backend/crates/db/src/lib.rs
backend/crates/db/src/pool.rs
backend/crates/db/src/migrate.rs
backend/crates/db/src/testing.rs
backend/crates/db/tests/db.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/error_response.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/health.rs
backend/crates/api/tests/http.rs
backend/crates/api/tests/ready.rs
backend/crates/server/Cargo.toml
backend/crates/server/src/main.rs
```

```lightjob-gate
docker compose -f infra/docker-compose.yml up -d --wait
cargo fmt --manifest-path backend/Cargo.toml --all -- --check
cargo clippy --manifest-path backend/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml --workspace --locked
node tools/check-file-size.mjs
```

## Requirements

R1: Local Postgres container.
- **The container.** `infra/docker-compose.yml` defines one service, `postgres`, running image `postgres:17-alpine`, with:
  - user, password and database all set to `app`;
  - the port bound to localhost only, as `127.0.0.1:${APP_DB_HOST_PORT:-55432}:5432`. The host port is configurable, so switching to 5432 later only needs `APP_DB_HOST_PORT=5432` and matching URLs in `.env`;
  - a named volume for its data;
  - a `pg_isready` healthcheck, so that `docker compose up -d --wait` returns once Postgres is ready.
- **Isolation from other projects.** The compose project name is neutral: set `name: app-dev` in the file.
- **Example settings.** `.env.example` documents the variables only:
  - `APP_DATABASE_URL=postgres://app:app@127.0.0.1:55432/app`
  - `APP_TEST_DATABASE_URL=postgres://app:app@127.0.0.1:55432/postgres`
  - `APP_DB_HOST_PORT=55432`
  - Add a comment that these are local development credentials only.

R2: Settings.
- **New settings.** `config::settings::Settings` gains two fields:
  - `database_url: Option<SecretUrl>`, from `APP_DATABASE_URL`. `SecretUrl` is a newtype in `settings.rs`. Its `Debug` and `Display` print only `postgres://***@host:port/db`, and it never prints the password. An accessor `expose()` returns the full string.
  - `db_max_connections: u32`, from `APP_DB_MAX_CONNECTIONS`, default 10, range 1 to 100.
- **Validation.** A URL that does not start with `postgres://` or `postgresql://` gives a `ConfigError` naming `APP_DATABASE_URL`.
- **Missing URL.** When the URL is missing, `database_url` is `None`. The server decides what that means (R6).

R3: kernel error.
- **New variant.** `AppError` gains `Unavailable`, with status 503, code `"unavailable"` and the message "Service unavailable".
- **JSON shape.** `api::error_response` renders it like every other error.

R4: The `db` crate.
- **Dependencies.**
  - Only `sqlx` 0.8 is added, with features `runtime-tokio`, `tls-rustls-ring-webpki`, `postgres`, `migrate`, `macros` and `uuid`.
  - Workspace dependencies already present may also be used: `kernel`, `tokio`, `thiserror`, `tracing` and `uuid`.
- **Runtime queries only.** Use runtime-checked queries (`sqlx::query`, `sqlx::query_as`). Do not use the `query!` macros, so builds need no database.
- **Pool (`pool.rs`).**
  - The pool is `pub struct Db { pool: PgPool }`.
  - `Db::connect(url: &str, max_connections: u32) -> Result<Db, DbError>`, with an acquire timeout of 5 s and an idle timeout of 10 min.
  - `Db::pool(&self) -> &PgPool`.
  - `Db::ping(&self) -> Result<(), DbError>` runs `SELECT 1` with a 2 s timeout.
- **Migrations (`migrate.rs`).** `Db::migrate(&self) -> Result<(), DbError>` runs the migrations embedded with `sqlx::migrate!("../../migrations")`.
- **Errors.**
  - `DbError` (thiserror) never contains the connection string.
  - `impl From<DbError> for kernel::AppError`. Connection, timeout and pool errors become `Unavailable`. Everything else becomes `Internal` with the details for logs only.
  - A unique violation becomes `Conflict { code: "conflict", ... }`. Postgres error code 23505 is mapped this way in `From<sqlx::Error>`.
- **Test harness (`testing.rs`).** It is behind a `testing` cargo feature, which other crates use as a dev-dependency.
  - `TestDb::create().await` reads `APP_TEST_DATABASE_URL`, creates a fresh database `test_<uuid-simple>`, connects a `Db` to it, runs the migrations and returns it.
  - `TestDb::db()` returns `&Db`.
  - `TestDb::drop_db(self).await` terminates its connections and drops the database.
  - If `APP_TEST_DATABASE_URL` is unset, it falls back to the value from `.env.example`, `postgres://app:app@127.0.0.1:55432/postgres`, so the gate works without setup.

R5: Migration 0001.
- `backend/migrations/0001_init.sql` contains only `CREATE EXTENSION IF NOT EXISTS citext;` and `CREATE EXTENSION IF NOT EXISTS pgcrypto;`.
- No tables are created in this job.

R6: API and server.
- **State.** `AppState` gains `db: Option<Db>`.
- **Readiness endpoint.** `GET /ready`:
  - When `db` is `Some` and `ping` succeeds, it returns 200 with `{"status":"ready"}`.
  - Otherwise it returns a JSON 503 `unavailable` error.
  - It never includes database details.
- **Health endpoint.** `GET /health` stays as it is, with no database check (liveness).
- **Server startup.**
  - If `APP_DATABASE_URL` is missing, the server logs an error and exits with code 1.
  - If it is present, the server connects and runs `migrate` on start when `APP_ENV` is `development` or `test`.
  - In `production`, the server does not migrate on start.
- **`server migrate`.** With a first CLI argument of `migrate`, the server runs the migrations and exits. It exits with 0 on success and 1 on failure.
- **No panics.** Connection and migration failures are logged with the redacted URL and exit with code 1. There is no panic.

R7: Tests.
- **`db/tests/db.rs`** covers E1–E4 against the docker Postgres through `TestDb`. Every test drops its database at the end.
- **`api/tests/ready.rs`** covers E5–E6.
- **`api/tests/http.rs`** may only change where `AppState::new` needs the new field.
- **Settings tests** in `settings.rs` cover E7–E8.

## Edge cases

E1: `TestDb::create()` produces a reachable database. `ping()` succeeds, and the `citext` and `pgcrypto` extensions exist (checked through `pg_extension`).
E2: Running `migrate()` twice is idempotent, so the second run succeeds.
E3: `Db::connect` to `postgres://app:wrong@127.0.0.1:55432/app`, or to an unused port, returns a `DbError`. Its `to_string()` does not contain `wrong`. Converted to `AppError`, it is `Unavailable`, or `Internal` for auth failures.
E4: A unique violation (a temp table with a unique column, inserted twice) maps to `AppError::Conflict`.
E5: `/ready` with a working `TestDb` returns 200 `{"status":"ready"}`.
E6: `/ready` with `db: None` returns 503 `{"error":{"code":"unavailable",...}}`, and the body contains no URL or host.
E7: `APP_DATABASE_URL=mysql://x` returns a `ConfigError` that names `APP_DATABASE_URL`. `APP_DB_MAX_CONNECTIONS=0` returns a `ConfigError` too.
E8: `format!("{:?}", settings)` with the URL `postgres://app:s3cret@h:1/db` does not contain `s3cret`.

## Deviations
None.
