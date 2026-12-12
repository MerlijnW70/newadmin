# 030j: Step-up freshness from the database clock only

## Overview
Today, step-up freshness mixes two clocks: `authenticated_at` is set by the database's `now()`, but `require_fresh` compares it with the server's `SystemTime::now()`. When the two clocks drift or step (which happens with containerized databases), a just-signed-in session can count as stale, or a stale one as fresh.

The tests that check "the session is fresh" also measured `now() - authenticated_at` in a range (`0.0..10.0`). A backward clock step, or a slow machine, made that range fail during the 027a judging, even though nothing was wrong.

Fix: freshness is decided by the database alone, in the same query that resolves the session. The server clock is no longer used for it.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Never squeeze code to fit a size limit.

```lightjob-scope
backend/crates/auth/src/lib.rs
backend/crates/auth/src/session.rs
backend/crates/auth/src/reauth.rs
backend/crates/api/src/session/extract.rs
backend/crates/api/src/routes/reminders.rs
backend/crates/auth/tests/passkey_login.rs
backend/crates/auth/tests/passkey_reauth.rs
backend/crates/auth/tests/reauth.rs
backend/crates/auth/tests/session_fresh.rs
backend/crates/api/tests/step_up_http.rs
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

R1: `SessionInfo` gets `fresh: bool`. `resolve_session` computes it in its SQL as `s.authenticated_at > now() - make_interval(secs => <STEP_UP_WINDOW>)`. A backward clock step therefore keeps a session fresh, and never makes it stale. `authenticated_at` stays in `SessionInfo`.

R2: `require_fresh(info)` drops its `now` parameter and checks only `info.fresh`. All callers are updated: `extract.rs` and `routes/reminders.rs`. `reauth::is_fresh` and its unit tests are removed, because nothing uses them any more, and so is its re-export in `auth/src/lib.rs`.

R3: Tests.
- **`passkey_login.rs`** and **`passkey_reauth.rs`**: replace the `0.0..10.0` age assertions.
  - After a sign-in or step-up, `resolve_session(...).fresh` is true.
  - For step-up, `authenticated_at` is later than the value the test backdated beforehand.
  - For sign-in, `authenticated_at` equals the session's `created_at`.
  - No test compares a database time with the server clock.
- **`reauth.rs`**: same approach; its helper uses `info.fresh`.
- **New `auth/tests/session_fresh.rs`**:
  - fresh right after creation;
  - stale after backdating `authenticated_at` by the window plus 1 second;
  - fresh again after step-up;
  - still fresh when `authenticated_at` lies 1 minute in the future (a backward clock step).
- **`step_up_http.rs`**: keeps passing, adjusted only if it called `require_fresh` or `is_fresh` directly.

## Edge cases

E1: A backward database clock step makes `authenticated_at` lie in the future. The session counts as fresh, because R1 compares with `>`. The window itself is not widened.

## Deviations
None.
