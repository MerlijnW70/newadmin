# 037: Verified email gates sign-in, and a reset reclaims the account

## Overview
A security audit found an account pre-hijacking path:
1. An attacker signs up with someone else's email address and never verifies it.
2. Password sign-in still works, because nothing checks `users.email_verified_at`.
3. Inside the fresh-session window the attacker enrolls a passkey, and can create a personal agent token.
4. The real owner later recovers the account through "forgot password". The reset marks the email verified and deletes sessions and trusted devices, but the attacker's passkey, TOTP and agent/OAuth grants survive. The attacker keeps access.

Structural fix, in two parts:
- **When mail is configured, a verified email is a precondition for every sign-in.** Password and passkey sign-in refuse an unverified account with `email_not_verified` and send a fresh verification mail. Without mail there is no way to verify, so nothing changes there (single-operator setups; 034's admin reset covers lockouts).
- **A password reset reclaims the account.** It proves control of the mailbox. When the email was not yet verified at reset time, every credential someone else could have added is removed: passkeys, TOTP and recovery codes. In every reset, all agent grants of the user (personal and OAuth, in every organization) are revoked together with their tokens. All of it happens in the reset's own transaction.

A password **change** by a signed-in user stays as it is: it does not revoke grants. That user is already in control and created those grants on purpose.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name: never write the name of any other product in code, tests, commits or notes.
- Fictional test data only, emails `@example.com`.
- Every new user-facing code gets `error.<code>` texts in both en and nl.

```lightjob-scope
backend/migrations/0047_verified_signin_events.sql
backend/crates/auth/src/login.rs
backend/crates/auth/src/passkey_login.rs
backend/crates/auth/src/password_reset.rs
backend/crates/auth/src/verify_email.rs
backend/crates/auth/src/codes.rs
backend/crates/auth/src/events.rs
backend/crates/auth/src/lib.rs
backend/crates/auth/src/testing.rs
backend/crates/auth/tests/verified_signin.rs
backend/crates/auth/tests/account_claim.rs
backend/crates/auth/tests/auth.rs
backend/crates/auth/tests/admin_reset.rs
backend/crates/auth/tests/login_alert.rs
backend/crates/auth/tests/mfa_login.rs
backend/crates/auth/tests/passkey_login.rs
backend/crates/auth/tests/password_reset.rs
backend/crates/auth/tests/device.rs
backend/crates/auth/tests/throttle.rs
backend/crates/auth/tests/signup_mail.rs
backend/crates/auth/tests/support/mod.rs
backend/crates/api/src/routes/auth.rs
backend/crates/api/src/routes/passkeys.rs
backend/crates/api/tests/auth_http.rs
backend/crates/api/tests/account_mail_http.rs
backend/crates/api/tests/signup_http.rs
backend/crates/api/tests/verified_signin_http.rs
backend/crates/api/tests/support/auth_client.rs
backend/crates/api/src/openapi.rs
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
packages/logic/src/login.ts
packages/logic/test/login.test.tsx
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

R1: One gate for verified sign-in (`verify_email.rs`).
- Add one function that every sign-in path calls after the credential is proven and before a session, MFA challenge or trusted-device shortcut is issued. It takes the connection, the user and the optional mail setup.
- With mail configured and `email_verified_at` NULL, it:
  - queues a fresh verification mail through the existing verification path, so its existing throttle applies: a throttled resend is silent, never an error;
  - records the event `signin_unverified`;
  - returns `AppError::Denied { code: EMAIL_NOT_VERIFIED }` (HTTP 403, code `email_not_verified`); if `Denied` does not map to 403, ask.
- With mail not configured, or with a verified email, it does nothing.
- The code is a `kernel::Code` declared once, as 035 requires.

R2: Every sign-in path uses the gate.
- **Password login** (`login.rs`): the gate runs only after the password is verified, so a wrong password still gives the existing 401 and the existing failure throttling. A refused unverified sign-in is **not** counted as a failed login and does not send a login alert. It is checked before the trusted-device shortcut and before an MFA challenge.
- **Passkey login** (`passkey_login.rs`, `finish_login`): the same gate after the assertion is verified.
- **MFA completion** needs no separate gate: it can only follow a password login that passed R1. A test proves an unverified user never reaches an MFA challenge.
- Signup without mail keeps returning 201 with a session, as before. Signup with mail keeps returning 202 without a session.
- Existing sessions are not touched.

R3: A reset reclaims the account (`password_reset.rs`).
In `confirm_reset`, inside the same transaction as the password update, and decided on the value of `email_verified_at` **before** the reset sets it:
- **Unverified at reset time:** delete the user's `passkeys`, `user_totp` and `recovery_codes` rows.
- **Always:** set `revoked_at` on every non-revoked `agent_grants` row of the user, in every organization, and on every non-revoked `agent_tokens` row of those grants. Existing values of `revoked_at` are kept (`coalesce`).
- Record one event `account_reclaimed` when anything in this requirement changed a row, in addition to the existing `password_reset` event.
- If row-level security on `agent_grants` / `agent_tokens` prevents the system transaction from updating rows across organizations, solve it in migration 0047 with the narrowest change that lets only this update through, and say how in the delivery notes. Do not disable RLS on those tables.
- The admin reset link from 034 ends in the same `confirm_reset`, so it gets the same behaviour without extra code.

R4: Migration `0047_verified_signin_events.sql`.
- Extend `auth_events_kind_check` with `signin_unverified` and `account_reclaimed`, keeping every existing value.
- Plus only what R3's last rule needs, if anything.

R5: HTTP and client.
- `POST` password login and passkey login finish return 403 `{ "code": "email_not_verified" }` per R1. Document the 403 response in the OpenAPI for both operations and regenerate the contract and client types.
- `packages/logic/src/login.ts` maps `email_not_verified` to a typed outcome, so the login form shows `error.email_not_verified` instead of a generic error.
- i18n `error.email_not_verified`:
  - en: `Confirm your email address first. We just sent you a new link.`
  - nl: `Bevestig eerst je e-mailadres. We hebben je net een nieuwe link gestuurd.`

R6: Tests.
- `auth/tests/verified_signin.rs` (new): E1 to E4.
- `auth/tests/account_claim.rs` (new): E5 to E7.
- `api/tests/verified_signin_http.rs` (new): one 403 for password login with mail configured and an unverified user, with the JSON code, and one 200 after verifying.
- Existing tests that sign in an unverified user with mail configured must verify the user first through a test helper in `auth/src/testing.rs` or the test support. Change only what this requires. If a test outside the scope list needs that change, ask instead of editing it.
- `packages/logic/test/login.test.tsx`: the new outcome.

## Edge cases

E1: Unverified, mail configured. The right password gives `email_not_verified`. One verification mail is queued, and the event `signin_unverified` is recorded. No session, no MFA challenge and no login alert are created, and the failure counter is unchanged. A wrong password for the same account still gives 401 and counts as a failure.

E2: Resend throttle. Ten refused sign-ins in a row queue no more verification mails than the existing resend throttle allows, and each still answers `email_not_verified`.

E3: After verifying. The same user verifies through the link and then signs in normally. A user with MFA gets the MFA challenge only after verifying.

E4: Without mail. With no mail setup, an unverified user signs in as before, with password and with passkey.

E5: Pre-hijack reclaimed.
- An unverified user has a passkey, TOTP with recovery codes, and one personal agent grant with tokens in each of two organizations.
- A password reset deletes the passkey, TOTP and recovery codes, and revokes both grants and all their tokens.
- The old agent token no longer authenticates, and the passkey can no longer sign in. In `auth/tests/account_claim.rs` (where `agents` cannot be used, because `agents` depends on `auth`) this is proven by the revocation columns that agent-token resolution checks: `revoked_at` set on the grant and on every token. `api/tests/verified_signin_http.rs` proves it end to end: after the reset, the old agent token gets 401.
- Events `password_reset` and `account_reclaimed` are recorded.

E6: Verified owner resets. A verified user with a passkey, TOTP and one agent grant resets the password. The passkey and TOTP stay, so the next sign-in still asks for MFA. The grant and its tokens are revoked, and `account_reclaimed` is recorded.

E7: Atomic. If the reset fails after its token is consumed, for example on a forced error inside the transaction, nothing is deleted or revoked and the token stays unused.

## Deviations
None.

## Answers (v2)
- q1: Yes. `auth/tests/admin_reset.rs` is in scope. In `e2_mfa_survives_an_admin_reset` only, mark the user verified before the reset through a new test helper `auth::testing::mark_verified(db, user)`, so that test keeps proving that MFA survives a reset for a verified owner.
- q2: Option (a): the SQL revocation check in `account_claim.rs`, plus a third HTTP test in `verified_signin_http.rs` where the old agent token gets 401 after the reset.
- q3: Yes, all three, changing only what R2 requires. `account_mail_http.rs` r3 and r4 take the unverified user's session from a router on the same database without account mail; `signup_http.rs` r4 verifies ann through her verification mail before signing in.
