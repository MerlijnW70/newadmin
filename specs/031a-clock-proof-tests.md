# 031a: Tests that do not depend on wall-clock order or timing

## Overview
Three gate runs failed on tests unrelated to the job being built:
- `outbox/tests/dispatch.rs`: a freshly emitted delivery was "not due". `available_at` (the default `now()` at insert) was later than `now()` in the next transaction, because the database clock in the Docker/WSL2 VM can step backward under load.
- `server/src/inbound.rs` `r6_the_poller_runs_until_it_is_stopped`: the test saw the unroutable row before the poller had acknowledged the message, and asserted the ack too early. That is an ordering race inside the test.

Job 024c fixed this class for send logs and 030j fixed it for step-up. This job removes the rest structurally: no test may rely on the database clock advancing between statements, and no test may assert a side effect before waiting for it. Production behaviour does not change.

Ground rules, as before:
- Change tests only, plus test helpers.
- No file over 500 lines.
- No comments.
- Never squeeze code to fit a size limit.

```lightjob-scope
backend/crates/outbox/tests/dispatch.rs
backend/crates/outbox/tests/admin.rs
backend/crates/outbox/tests/support/mod.rs
backend/crates/mail/tests/sender.rs
backend/crates/peppol/tests/sender.rs
backend/crates/peppol/tests/inbound.rs
backend/crates/api/tests/outbox_http.rs
backend/crates/server/src/inbound.rs
backend/crates/server/src/account_mail.rs
backend/crates/server/src/reminders.rs
backend/crates/server/src/worker.rs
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

R1: "Due" without the wall clock.
- Wherever a test asserts that a delivery is due, or not due, it compares `available_at` with a value from the same row or event. Examples:
  - `available_at <= e.created_at` means "due at creation";
  - `available_at > e.created_at` means "backed off".
- Never compare with `now()` from a later statement.
- Before a tick that must claim a delivery, tests set `available_at = '-infinity'` through a helper `make_due`, instead of `now()`.
- Tests that check backoff compare the stored `available_at` with the stored attempt time, never with the clock.

R2: Wait for every side effect before asserting it. In the poller and loop tests in `server/src/*.rs`, each assertion on an effect waits first, bounded by `tokio::time::timeout(WAIT, …)`, until that effect is visible. Effects include an ack, a row, a sent mail and a prepared reminder. Polling one effect and then asserting a different one is not allowed.

R3: Audit the listed files for the same two patterns and fix each occurrence. The notes list every changed assertion with its file and test name.

R4: No production code changes. The tests of `outbox`, `mail`, `peppol`, `server` and `api --test outbox_http` must pass 5 runs in a row in the worker's clone, one cargo process at a time. Report the 5 results in the notes, without timings.

## Edge cases

E1: A forward clock jump during a test must not make a backed-off delivery count as "due" in an assertion. R1 covers this: the comparison is with stored values.

## Deviations
None.
