# 045: Throttles are atomic, sign-up is throttled, AI use has a daily budget

## Overview
A security audit found three abuse paths:

1. **Throttles check, then act.** `take_slot` and password login first count attempts (`is_blocked`) and only later record one, in separate statements or transactions. Under `READ COMMITTED`, N parallel requests all see the old count, so the 5-per-15-minutes limit per email and IP becomes N per burst. The MFA attempt counter reads, then increments, the same way.
2. **Sign-up has no rate limit.** Each call hashes a password with Argon2, creates a user and an organization, and sends a verification mail to an address the caller chooses: CPU and mail-reputation abuse.
3. **AI calls have no budget.** Any member can drive model rounds without limit. `ai_usage` is recorded but never enforced.

Structural fix:
- One atomic **reserve** step for every throttle: lock the throttle keys, count, refuse or insert, in one transaction. Password login reserves **before** the expensive hash and releases on success, so a burst can never exceed the limit.
- Sign-up gets its own per-IP scope through the same reserve.
- A per-organization **daily token budget** is checked before every model call, from `ai_usage`.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines. Move inline tests to a sibling `*_tests.rs` file where a file would otherwise pass the limit.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name: never write the name of any other product in code, tests, commits or notes.
- Fictional test data only, emails `@example.com`, test IPs from documentation ranges. Workers never call external APIs.
- Every new user-facing code is a `kernel::Code`, declared once, with `error.<code>` texts in both en and nl.

```lightjob-scope
backend/migrations/0054_signup_throttle.sql
backend/crates/auth/tests/password_change.rs
backend/crates/auth/src/mfa.rs
backend/crates/auth/src/passkey_login.rs
backend/crates/auth/src/password_change.rs
backend/crates/auth/src/reauth.rs
backend/crates/auth/src/password_reset.rs
backend/crates/auth/src/verify_email.rs
backend/crates/api/src/error_response.rs
backend/crates/proposals/src/apply.rs
backend/crates/server/src/eval.rs
backend/crates/auth/src/throttle.rs
backend/crates/auth/src/throttle_tests.rs
backend/crates/auth/src/login.rs
backend/crates/auth/src/mfa_login.rs
backend/crates/auth/src/signup.rs
backend/crates/auth/tests/throttle.rs
backend/crates/auth/tests/throttle_race.rs
backend/crates/auth/tests/mfa_login.rs
backend/crates/auth/tests/signup.rs
backend/crates/auth/tests/signup_mail.rs
backend/crates/api/src/routes/auth.rs
backend/crates/api/tests/signup_http.rs
backend/crates/api/tests/login_throttle_http.rs
backend/crates/config/src/ai.rs
backend/crates/config/tests/ai.rs
backend/crates/kernel/src/error.rs
backend/crates/kernel/src/codes.rs
backend/crates/ai/src/usage.rs
backend/crates/ai/src/budget.rs
backend/crates/ai/src/lib.rs
backend/crates/ai/src/agent.rs
backend/crates/ai/tests/budget.rs
backend/crates/ai/tests/support/mod.rs
backend/crates/extraction/src/run.rs
backend/crates/api/src/routes/ai_chat.rs
backend/crates/api/src/routes/ai_quote.rs
backend/crates/api/src/routes/inbox.rs
backend/crates/api/tests/ai_budget_http.rs
backend/crates/api/src/openapi.rs
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
docs/operations.md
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

R1: Atomic reserve (`auth/src/throttle.rs`).
- `take_slot` becomes atomic. In one transaction it takes `pg_advisory_xact_lock` on every key of the path (`keys(path)`), in ascending order of a stable 64-bit value derived from scope and key hash, so concurrent callers never deadlock. Then it counts, refuses with `RateLimited` when any key is at its limit, and otherwise inserts the attempt rows, then commits.
- Every other place that counts and then records an attempt uses `take_slot` (or the same locked helper inside an existing transaction). No caller may call `is_blocked` and `record_failure_in` separately any more; if `is_blocked` has no remaining caller outside tests, remove it from the public API.

R2: Password login reserves before hashing (`auth/src/login.rs`).
- The attempt is reserved through R1 **before** the password is verified.
- On success, the reserved attempts are released with the existing `clear_success` logic for the success key, and the per-IP and per-email reservations of this attempt are removed too, so a successful sign-in does not use up the user's budget. On failure they stay, which is today's failure record.
- The externally visible behaviour stays: the same status codes, events and alert mails as before for every outcome. Only the race disappears.

R3: MFA attempts (`auth/src/mfa_login.rs`).
- The challenge's attempt counter is incremented atomically: one `UPDATE ... SET attempts = attempts + 1 WHERE id = $1 AND attempts < $max RETURNING attempts`. No row returned means the limit is reached, with today's error.

R4: Sign-up throttle.
- New scope `Scope::Signup` keyed on the client IP: at most 10 sign-ups per hour per IP, through `take_slot`, taken before hashing, for both the mail and the no-mail flow. Over the limit: HTTP 429 with the existing rate-limit response.
- Existing signup scopes (`SignupExisting`) stay.

R5: Daily AI budget (`config/src/ai.rs`, `ai/src/budget.rs`).
- Setting `ai.daily_token_budget` (environment variable following the existing naming in `config/src/ai.rs`), a positive integer of input plus output tokens per organization per day, default `2000000`. Document it in `docs/operations.md`.
- `ai::budget::ensure_within(conn, tenant, budget)` sums `input_tokens + output_tokens` of `ai_usage` for the organization since midnight Europe/Amsterdam. At or over the budget it returns `AppError::RateLimited`-style refusal with code `ai_budget_exhausted` (HTTP 429). `AppError::RateLimited` carries no code today; add a coded 429 the same way other coded variants are built (for example extend `RateLimited` into a variant with a code, keeping `rate_limited` as the default code), and update every match on it.
- It is called before **every** model call: chat and reconcile turns (before each round), quote drafting, inbox extraction, and the eval CLI is exempt. A turn that hits the budget mid-way stops before the next round and returns what it has, plus the refusal code.

R6: Texts (en / nl).
- `ai_budget_exhausted`: `The AI budget for today is used up. It resets at midnight.` / `Het AI-budget voor vandaag is op. Het wordt om middernacht weer aangevuld.`

R7: Tests.
- `auth/tests/throttle_race.rs` (new): E1, E2.
- `auth/tests/mfa_login.rs`: E3.
- `auth/tests/signup.rs` or `api/tests/signup_http.rs`: E4.
- `ai/tests/budget.rs` (new) and `api/tests/ai_budget_http.rs` (new): E5, E6.
- Existing throttle and login tests keep passing; adapt only assertions about the number of rows in `login_attempts`, and list each in the delivery notes.

R8 (v2): Decisions.
- Migration 0054 adds `signup` to the login-attempt scopes.
- Every throttled path reserves through one helper (`reserve_in` inside a transaction, `reserve` committed), which takes the sorted advisory locks, counts and inserts in one step; outcomes that must not count release exactly their reserved rows. This applies to MFA, passkey login and re-authentication, password change, re-authentication, password reset and email verification.
- The coded 429 is a new variant `AppError::LimitReached { code }`, next to `RateLimited`, following the existing plain/coded pairs (`Forbidden`/`Denied`, `Unauthorized`/`Unauthenticated`).
- The budget is `AiSettings.daily_token_budget`; the eval CLI runs without it.
- A chat turn that reaches the budget after its first round records that round's usage and answers 429 `ai_budget_exhausted`; no proposal is created from a partial turn.
- (v3) `auth/tests/password_change.rs` e2 ages the oldest `password_change` attempt, not the oldest row of any scope, since sign-ups now record one too.

## Edge cases

E1: Burst. Twenty concurrent wrong-password logins for one email from one IP produce exactly 5 that reach password verification and 15 refused with 429. The test counts how many reached verification through the recorded `login_failed` events, not through timing.

E2: Success frees. Four wrong passwords, then the right one, then four wrong ones again: the fifth wrong attempt after the success is still allowed, as today.

E3: MFA burst. Ten concurrent wrong TOTP codes on one challenge: at most 5 are evaluated; the rest get the existing limit error.

E4: Sign-up. The eleventh sign-up from one IP within an hour gets 429 and creates no user, organization or mail. Another IP can still sign up.

E5: Budget. With a budget of 1000 tokens and recorded usage of 1000 today, a chat request gets 429 `ai_budget_exhausted` and the provider is not called (the fake provider records zero calls). Usage recorded yesterday (Amsterdam time) does not count.

E6: Mid-turn. With room for one round only, a scripted two-round turn stops after the first round, records that round's usage, and returns `ai_budget_exhausted`.

## Deviations
None.
