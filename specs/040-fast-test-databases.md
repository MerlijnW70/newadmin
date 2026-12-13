# 040: Fast test databases and hashing

## Overview
The full `cargo test` takes about 11 minutes, which slows every job and every gate. A code-health audit found two dominant causes:

1. **Every database test migrates from scratch.** `db::testing::TestDb::create` creates an empty database and runs all migrations (46 and counting). About 376 tests do this.
2. **Password hashing runs unoptimized.** Tests are built with the dev profile, so the Argon2 dependency runs without optimization at production cost, in about 350 register, signup and login calls.

Structural fix:
- Migrate **once** into a template database that is identified by the exact set of migrations, then create each test database as a copy of that template (`CREATE DATABASE ... TEMPLATE ...`). A copy takes milliseconds.
- Build the hashing dependencies with optimization in the dev and test profiles. Production cost parameters do not change, so tests still prove the real configuration.

Behaviour of every test stays the same: each test still gets its own fresh, fully migrated database.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name: never write the name of any other product in code, tests, commits or notes.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/crates/db/Cargo.toml
backend/crates/db/src/testing.rs
backend/crates/db/src/migrate.rs
backend/crates/db/src/template.rs
backend/crates/db/src/lib.rs
backend/crates/db/tests/template.rs
docs/development.md
```

```lightjob-gate
docker compose -f infra/docker-compose.yml up -d --wait
cargo fmt --manifest-path backend/Cargo.toml --all -- --check
cargo clippy --manifest-path backend/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml --workspace --locked
pnpm install --frozen-lockfile
pnpm -r run typecheck
pnpm --filter @app/web run build
pnpm -r run test
node tools/check-file-size.mjs
```

## Requirements

R1: Migration identity (`migrate.rs`).
- Keep the embedded migrator in one place (one `sqlx::migrate!` call), and expose a function that returns a stable identity of the embedded migrations: a hex SHA-256 over every migration's version and checksum, in version order.
- `Db::migrate` keeps its behaviour.

R2: Template database (`template.rs`, available only with the existing `testing` feature).
- The template is named `test_template_<first 16 hex chars of the identity>`.
- Getting the template:
  1. Connect to the admin database (the same URL logic as today).
  2. Take a **session-level advisory lock** with a fixed key on that admin connection, so concurrent test processes, including separate checkouts that share one Postgres, never build the same template twice at once.
  3. If a database with that name exists and is marked as a template (`pg_database.datistemplate`), use it.
  4. Otherwise, drop any half-built database with that name, create it, run the migrations through a pool that is closed afterwards, mark it with `ALTER DATABASE ... IS_TEMPLATE true` and `ALLOW_CONNECTIONS false`, and use it.
  5. Release the lock.
- Within one test process, the template name is resolved once (a process-wide once-cell), so later tests skip the lock entirely.
- A template is only ever marked ready after its migrations completed, so a crash mid-build leaves an unmarked database that the next run rebuilds.
- Templates of other migration sets are left alone, because another checkout may be using them. Clean-up is manual and documented (R4).

R3: Test databases come from the template (`testing.rs`).
- `TestDb::create` creates `test_<uuid>` with `CREATE DATABASE "test_<uuid>" TEMPLATE "<template>"` and connects to it. It no longer runs migrations itself.
- When the copy fails because the template is briefly in use (SQLSTATE `55006`), it retries with a short back-off, at most 20 times. Any other error is returned.
- `drop_db` is unchanged.
- The public API of `TestDb` does not change, so no test file changes.

R4: Optimized hashing in tests (`backend/Cargo.toml`), and docs.
- Add `[profile.dev.package.argon2]` with `opt-level = 3`, and the same for the hashing crates it uses for its inner loops (`blake2` and any other crate that the Argon2 computation spends its time in, as listed by `cargo tree -p argon2`). Production profiles do not change.
- `docs/development.md` (create the file if it does not exist) gets a short section on test databases: they are copies of `test_template_<id>`, a new migration builds a new template on the next test run, and old templates can be removed with `DROP DATABASE` after `ALTER DATABASE ... IS_TEMPLATE false`.

R4b: Few connections per test (v2).
- The merge run of delivery 1 failed with Windows error 10048 ("address already in use") while connecting to Postgres: faster tests open and close TCP connections faster than closed sockets leave TIME_WAIT, so the ephemeral port range runs out. About 1,800 sockets to the test database port were still in TIME_WAIT after the run.
- One **process-wide admin connection**, opened once and guarded by an async mutex, is reused for resolving the template, every CREATE DATABASE and every DROP DATABASE. Reconnect once when it is broken; never open a new admin connection per test.
- The pool of each test database opens connections lazily and keeps no idle minimum, so a test that needs one connection opens one.
- In the delivery notes, report the number of TCP connections the full `cargo test` opens to the database port before and after (for example by counting sockets in TIME_WAIT to that port right after each run, on an otherwise idle machine), next to the timings.

R5: Tests (`db/tests/template.rs`, new).
- E1 to E4.
- Report in the delivery notes the wall time of the full `cargo test` step of the gate before (from the pinned commit) and after this change, measured on the same machine.

## Edge cases

E1: Same migrations, same template. Two `TestDb::create` calls in one process use one template; both databases have every migration applied (`_sqlx_migrations` row count equals the number of embedded migrations) and are independent: a row inserted in one is absent in the other.

E2: Concurrent processes. Two tasks that each resolve the template through separate admin connections at the same time (simulating two processes, bypassing the once-cell) end with exactly one template database and no error.

E3: Half-built template. A database with the template name that exists but is **not** marked as a template is dropped and rebuilt, and the result is marked.

E4: Identity. The identity is 64 lowercase hex characters, stable across calls, and changes when the list of (version, checksum) pairs changes (tested on the pure function with two hand-made lists).

## Deviations
None.
