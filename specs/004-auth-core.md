# 004: Auth Core: Passwords, Sessions, Login Throttling (no HTTP yet)

## Overview
This job builds on 003 (merged). What already exists:
- Tables `organizations`, `users` and `memberships`, protected by RLS.
- Role `app_tenant`.
- `Db::tenant_tx` and `Db::system_tx`.
- kernel ids `TenantId`, `UserId` and `MembershipRole`.

This job adds the **auth core** as a new crate `auth`. It covers password hashing, server-side sessions, CSRF tokens, login throttling and sign-up. All of it is plain Rust functions over `Db` and is tested against Postgres. The **HTTP endpoints, cookies and extractors come in 005**, so this job adds no routes.

Security baseline, following OWASP guidance:
- Passwords are hashed with argon2id.
- Session and CSRF tokens are 256-bit random values. Only their SHA-256 hashes are stored.
- The same generic error is returned for an unknown email and for a wrong password.
- Login attempts are throttled through Postgres, so throttling works across multiple instances.

Ground rules, as before:
- Add only what is listed here.
- No Rust file may exceed 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No code comments.
- No product name outside `app.toml`.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0003_auth.sql
backend/crates/auth/Cargo.toml
backend/crates/auth/src/lib.rs
backend/crates/auth/src/password.rs
backend/crates/auth/src/token.rs
backend/crates/auth/src/session.rs
backend/crates/auth/src/throttle.rs
backend/crates/auth/src/signup.rs
backend/crates/auth/src/login.rs
backend/crates/auth/tests/auth.rs
```

```lightjob-gate
docker compose -f infra/docker-compose.yml up -d --wait
cargo fmt --manifest-path backend/Cargo.toml --all -- --check
cargo clippy --manifest-path backend/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml --workspace --locked
node tools/check-file-size.mjs
```

## Requirements

R1: Migration `0003_auth.sql`.
- **`user_credentials`**:
  - `user_id uuid PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE`
  - `password_hash text NOT NULL`
  - `updated_at timestamptz NOT NULL DEFAULT now()`
- **`sessions`**:
  - `token_hash bytea PRIMARY KEY`
  - `user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE`
  - `active_organization_id uuid NULL REFERENCES organizations(id) ON DELETE SET NULL`
  - `csrf_hash bytea NOT NULL`
  - `created_at timestamptz NOT NULL DEFAULT now()`
  - `last_seen_at timestamptz NOT NULL DEFAULT now()`
  - `expires_at timestamptz NOT NULL`
  - an index on `user_id`
- **`login_attempts`**:
  - `id bigserial PRIMARY KEY`
  - `key_hash bytea NOT NULL`
  - `attempted_at timestamptz NOT NULL DEFAULT now()`
  - an index on `(key_hash, attempted_at)`
- **Access**:
  - ENABLE and FORCE RLS on all three tables.
  - Grant **nothing** on them to `app_tenant`, and add no policies. They are reachable only through `system_tx`, so a tenant session can never read credentials or sessions.

R2: Dependencies. Add only these:
- `argon2` 0.5, with its default features
- `rand` 0.8 (feature `std_rng`), using `OsRng`
- `sha2` 0.10
- `base64` 0.22
- `subtle` 2, for constant-time comparison

The crate may also use the existing workspace dependencies: `kernel`, `db` (dev: feature `testing`), `sqlx`, `tokio`, `thiserror`, `tracing`, `serde` and `uuid`.

R3: Passwords (`password.rs`).
- **Validation.** `validate_password(&str) -> Result<(), AppError>` accepts 12 to 128 characters, counted as chars. Otherwise it returns `AppError::Validation` with field `password` and code `password_length`.
- **Hashing.** `hash_password(String) -> Result<String, AppError>` produces an argon2id PHC string with the parameters m=19456 KiB, t=2, p=1 and a random salt. It runs inside `tokio::task::spawn_blocking`.
- **Verifying.** `verify_password(String, String) -> Result<bool, AppError>` runs inside `spawn_blocking` and returns `false` on a mismatch. An unparseable stored hash returns `AppError::Internal`.
- **Dummy hash.** `DUMMY_HASH` is a constant valid argon2id hash. `login` verifies against it when the email is unknown, so that response timing does not reveal whether an account exists.

R4: Tokens (`token.rs`).
- **Generating.** `Token::generate()` creates 32 bytes from `OsRng`.
- **Encoding.** `Token::encode() -> String` uses URL-safe base64 without padding, giving 43 characters. `Token::decode(&str) -> Option<Token>` rejects any input whose length or alphabet is wrong.
- **Hashing.** `Token::hash() -> [u8; 32]` is the SHA-256 of the raw bytes.
- **Comparing.** `constant_time_eq(&[u8], &[u8]) -> bool` uses `subtle`.
- **No leaks.** `Debug` for `Token` prints `Token(***)`.

R5: Sessions (`session.rs`). All database access goes through `system_tx`.
- **Constants.**
  - `SESSION_TTL` = 30 days (absolute).
  - `SESSION_IDLE` = 7 days.
  - `TOUCH_INTERVAL` = 5 minutes.
- **Creating.** `create_session(db, user, active_org: Option<TenantId>) -> Result<NewSession, AppError>`.
  - It returns `NewSession { token: Token, csrf: Token }`.
  - It stores only the hashes.
  - `expires_at` is `now() + SESSION_TTL`.
- **Resolving.** `resolve_session(db, &Token) -> Result<Option<SessionInfo>, AppError>`.
  - `SessionInfo { user_id, active_organization_id: Option<TenantId>, csrf_hash: [u8;32] }`.
  - It returns `None` if any of these hold:
    - the session is missing;
    - `expires_at` has passed;
    - `last_seen_at` is older than `SESSION_IDLE`;
    - the user has `disabled_at` set.
  - When `last_seen_at` is older than `TOUCH_INTERVAL`, it updates `last_seen_at`.
- **Checking CSRF.** `verify_csrf(&SessionInfo, &str) -> bool` decodes the token and compares its hash in constant time.
- **Ending sessions.**
  - `revoke_session(db, &Token)` deletes one session.
  - `revoke_all_for_user(db, UserId)` deletes all of a user's sessions.
- **Switching organization.** `set_active_organization(db, &Token, TenantId)` succeeds only if the user is a member of that organization. Otherwise it returns `AppError::Forbidden`.
- **Rotating.** `rotate(db, &Token) -> Result<NewSession, AppError>` deletes the old session and creates a fresh one with the same user and active organization. This is used after login and after a privilege change.

R6: Throttling (`throttle.rs`). It works through Postgres via `system_tx`, so it holds across instances.
- **Keys.** There are two keys:
  - `email:<lowercased, trimmed email>`
  - `ip:<ip string>`

  Each key is stored as the SHA-256 of the key string, never as plain text.
- **Limits.** `LOGIN_WINDOW` = 15 minutes. `MAX_PER_EMAIL` = 5 failures. `MAX_PER_IP` = 50 failures.
- **Checking.** `check_login_allowed(db, email, ip) -> Result<(), AppError>` returns `AppError::RateLimited` if either key has at least its maximum number of failures inside the window.
- **Recording.**
  - `record_failure(db, email, ip)` inserts two rows, one per key.
  - `clear_email(db, email)` deletes that email key's rows after a successful login.
- **Pruning.** `prune(db)` deletes rows older than the window. It is called opportunistically inside `record_failure`.

R7: Sign-up (`signup.rs`).
- **Signature.** `signup(db, SignupInput { email, password, display_name, organization_name }) -> Result<SignupResult, AppError>`.
- **Validation.** It validates everything and returns a single `AppError::Validation` that lists every failing field:
  - `email`: trimmed and lowercased; at most 254 characters; exactly one `@`, with non-empty text on both sides.
  - `password`: as in R3.
  - `display_name` and `organization_name`: 1 to 120 characters after trimming.
- **Writes.** In one `system_tx`, it creates the user, the credentials, an organization and an `owner` membership.
- **Organization slug.** The slug is derived from the organization name:
  1. lowercase it;
  2. turn runs of non-`[a-z0-9]` characters into `-`;
  3. trim the dashes;
  4. pad with `org` if the result is shorter than 2 characters;
  5. cut it to 50 characters.

  If the slug is already taken, append `-<6 random [a-z0-9]>` and retry, up to 5 times.
- **Existing email.** If the email already exists, it returns `AppError::Conflict { code: "email_taken", .. }`.
- **Result.** It returns `SignupResult { user_id, organization_id, session: NewSession }`, which creates the session with the new organization active.

R8: Login (`login.rs`).
- **Signature.** `login(db, email, password, ip) -> Result<LoginResult, AppError>`.
- **Steps.**
  1. Run `check_login_allowed`.
  2. Look up the user and their credentials.
  3. Verify the password. When the user is unknown or disabled, verify against `DUMMY_HASH` instead.
- **Failure.** On failure it runs `record_failure` and returns `AppError::Unauthorized`. The response is identical for an unknown email, a wrong password and a disabled user.
- **Success.**
  1. Run `clear_email`.
  2. Choose the active organization: the user's oldest membership, or `None` if they have none.
  3. Create the session.
  4. Return `LoginResult { user_id, active_organization_id, session: NewSession }`.

R9: Tests (`tests/auth.rs`, using `TestDb`). Cover E1–E10. Unit tests for the pure functions live in their own modules.

## Edge cases

E1: `hash_password` followed by `verify_password` succeeds with the right password and fails with a wrong one. The hash starts with `$argon2id$v=19$m=19456,t=2,p=1$`.
E2: Passwords of 11 and 129 characters are rejected with code `password_length`. A password of 12 multi-byte characters is accepted.
E3: `Token` round-trips through `encode` and `decode`. `decode` rejects a 42-character string, a string containing `+`, and an empty string. `format!("{:?}", token)` does not contain the encoded token.
E4: After sign-up there are exactly one user, one credential, one organization and one `owner` membership, and the session resolves to the new organization. The `sessions` table holds no plain token: no stored `token_hash` equals the token's raw bytes.
E5: Signing up again with the same email in different case returns `Conflict` with `email_taken`. Two sign-ups with organization name "Acme" both succeed with different slugs.
E6: A validation error lists every failing field at once, for example a bad email and a short password together.
E7: A login with a wrong password, a login with an unknown email and a login for a disabled user all return `AppError::Unauthorized`, and each records a failure.
E8: After 5 failed logins for one email, the 6th attempt, even with the correct password, returns `RateLimited`. A successful login before the limit is reached clears that email's failure count.
E9: Sessions.
- A session whose `expires_at` is set in the past resolves to `None`.
- So does a session with `last_seen_at` set 8 days back.
- Both are arranged by updating the row through `system_tx`.
- `revoke_session` makes a session resolve to `None`.
- `rotate` returns new tokens, the old token resolves to `None`, and the new one resolves to the same user and organization.
E10: Tenancy and CSRF.
- `set_active_organization` to an organization the user is not a member of returns `Forbidden`.
- Inside a `tenant_tx`, any SELECT on `sessions` or `user_credentials` fails with a permission error.
- `verify_csrf` succeeds with the right CSRF token and fails with the session token or a garbage string.

## Deviations
None.
