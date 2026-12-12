# 030h: Account mail flows (Auth 2027 A4)

## Overview
Now that mail exists (025a), the account flows that need it are added:
1. **Email verification** after sign-up, with resend.
2. **Password reset** that does not reveal which accounts exist. Everything is single-use, short-lived and hashed, and the reset ends every session.
3. **New sign-in alerts**, sent when a login trusts a new device.

Account mail is not tenant data. It gets its own small, system-scoped queue with retries, instead of the tenant outbox. The links in these mails carry secrets, so each queued body is sealed with the data key and wiped once the mail is final. All text is NL or EN, following the user's `locale`.

The web pages that open the links (`/verify-email`, `/reset-password`) are a separate minimal job (030i). Enumeration-safe sign-up is also a separate job, because it changes the registration UI.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only: `@example.com`.
- No network in tests.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0038_account_mail.sql
backend/crates/auth/Cargo.toml
backend/crates/auth/src/lib.rs
backend/crates/auth/src/events.rs
backend/crates/auth/src/throttle.rs
backend/crates/auth/src/login.rs
backend/crates/auth/src/mfa_login.rs
backend/crates/auth/src/passkey_login.rs
backend/crates/auth/src/signup.rs
backend/crates/auth/src/verify_email.rs
backend/crates/auth/src/password_reset.rs
backend/crates/auth/src/account_mail.rs
backend/crates/auth/src/account_mail_text.rs
backend/crates/auth/tests/verify_email.rs
backend/crates/auth/tests/password_reset.rs
backend/crates/auth/tests/account_mail.rs
backend/crates/auth/tests/login_alert.rs
backend/crates/api/src/routes/auth.rs
backend/crates/api/src/routes/passkeys.rs
backend/crates/api/tests/auth_http.rs
backend/crates/auth/tests/auth.rs
backend/crates/auth/tests/device.rs
backend/crates/auth/tests/mfa.rs
backend/crates/auth/tests/mfa_login.rs
backend/crates/auth/tests/passkey.rs
backend/crates/auth/tests/passkey_login.rs
backend/crates/auth/tests/passkey_reauth.rs
backend/crates/auth/tests/password_change.rs
backend/crates/auth/tests/reauth.rs
backend/crates/auth/tests/security.rs
backend/crates/auth/tests/signup.rs
backend/crates/auth/tests/throttle.rs
backend/crates/mail/src/lib.rs
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/account_mail.rs
backend/crates/api/src/session/csrf.rs
backend/crates/api/src/idempotency/middleware.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/account_mail_http.rs
backend/crates/api/tests/contract.rs
backend/crates/server/src/main.rs
backend/crates/server/src/account_mail.rs
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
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

R1: Migration `0038_account_mail.sql`.
- `users` gains `email_verified_at timestamptz NULL`.

**`account_tokens`** (system-scoped)

| Column | Definition |
|---|---|
| `token_hash` | bytea PK; SHA-256 |
| `user_id` | FK, cascade |
| `purpose` | `verify_email` or `password_reset` |
| `email` | text; the address the token was issued for |
| `expires_at` | timestamptz |
| `used_at` | NULL |
| `created_at` | timestamptz |

**`account_mails`** (system-scoped)

| Column | Definition |
|---|---|
| `id` | uuid |
| `user_id` | FK, cascade |
| `kind` | `verify_email`, `password_reset` or `login_alert` |
| `to_address` | text |
| `subject` | text |
| `sealed_body` | bytea NULL |
| `status` | `queued`, `sent` or `failed` |
| `attempts` | int |
| `next_attempt_at` | timestamptz |
| `error_code` | NULL |
| `created_at` | timestamptz |
| `sent_at` | NULL |

The app role reaches both tables only through `system_tx`, like `oauth_clients`.

R2: Queue (`auth/src/account_mail.rs`, `account_mail_text.rs`, `server/src/account_mail.rs`).
- `enqueue(conn, user, kind, subject, body)` runs inside the caller's transaction. It seals the body with `auth::sealed::seal` under the user id and the data key.
- The text module renders the subject and body per kind in `nl` and `en`, from the user's `locale`. Links are `<APP_PUBLIC_ORIGIN>/verify-email#token=<t>` and `<APP_PUBLIC_ORIGIN>/reset-password#token=<t>`. The token is in the fragment, so it never reaches server logs.
- The server poller:
  - runs every 5 s when the mail mode is not `disabled`;
  - claims due `queued` rows with `FOR UPDATE SKIP LOCKED`, at most 20 per round;
  - opens the body and sends it through the 025a `Mailer`, from `APP_MAIL_FROM`, with no attachments.
- Results:
  - **sent:** set `sent_at`, and set `sealed_body` to NULL.
  - **Retryable:** `attempts += 1`, with `next_attempt_at` from `outbox::backoff`. After 8 attempts the row becomes `failed`, with `sealed_body` NULL.
  - **Permanent:** `failed`, with `sealed_body` NULL.
- Logs carry only the mail id, the kind and the outcome.

R3: Email verification (`verify_email.rs`).
- **Sign-up** (`signup.rs`): in the same transaction, issue a `verify_email` token (24 h, 32 random bytes, base64url) and enqueue the mail.
- **`POST /api/v1/auth/verify-email { token }`** (public; CSRF-exempt like login)
  - A valid, unused, unexpired token whose `email` still equals the user's email sets `email_verified_at`, marks the token used, and records the security event `email_verified`.
  - Anything else is 400 `token_invalid`, with one response for every failure.
- **`POST /api/v1/account/verify-email/resend`** (`CurrentUser`)
  - Already verified: 409 `email_already_verified`.
  - Otherwise it invalidates earlier unused verification tokens, issues a new one and enqueues the mail.
  - Throttle: 3 per user per hour, through a new throttle scope `verify_resend`.
- The session body (`/auth/session`) exposes `email_verified: bool`.

R4: Password reset (`password_reset.rs`).

**`POST /api/v1/auth/password-reset { email }`** (public)
- Always 202 with an empty body, whether or not the account exists.
- When a user exists for the normalized email: invalidate earlier unused reset tokens, issue a `password_reset` token (30 min), and enqueue the mail.
- Throttle: 5 per email per hour and 20 per IP per hour, through new scopes `reset_email` and `reset_ip`. A throttled request still answers 202, so throttling reveals nothing.
- Response timing: the work for an unknown email still includes the token generation and hashing. Nothing is queued for it.

**`POST /api/v1/auth/password-reset/confirm { token, new_password }`** (public)
- Invalid, used or expired tokens, or a token whose email no longer matches the user: 400 `token_invalid`.
- The new password goes through the full 030g policy and screening. Its field errors keep their existing codes.
- On success, in one transaction:
  - set the password (Argon2id) and clear `password_change_required`;
  - mark the token used and invalidate the user's other reset tokens;
  - revoke every session and every trusted device;
  - set `email_verified_at` if it is NULL, because the user proved control of the mailbox;
  - record the security event `password_reset`;
  - enqueue a `login_alert`-style notice with the subject "password changed".
- No session is created; the user signs in normally afterwards. TOTP and passkeys stay in force, so a reset never bypasses a second factor.

R5: New sign-in alert.
- Where a login (password, MFA or passkey) trusts a new device and records `device_trusted`, enqueue a `login_alert` mail in the same transaction.
- It holds the time (Europe/Amsterdam, formatted for the locale), the browser and OS summary from the cut user agent, and the instruction to change the password and review sessions if this was not the user.
- It does not include the IP address.
- Sign-up issues no trusted device, so it queues only the verification mail and no alert. The first login that trusts a device does send an alert.

R5b: Wiring.
- `auth::signup`, `auth::login` and `auth::finish_login` take `mail: Option<MailSetup { key, origin }>`. The api builds it from `settings.data_key` and `settings.webauthn.origin`.
- With `None`, sign-up and login proceed and queue nothing. Resend and reset-confirm answer 503 `unavailable`. The reset request stays 202.
- The server poller runs only when the mail mode is not `disabled` and a data key is set.
- Existing callers and tests only gain the extra argument. `auth_http.rs` gains `email_verified` in the exact session JSON.

R6: API and contract.
- The four routes are in the contract, and the api-client is regenerated.
- The public routes are CSRF-exempt, like login. The contract test's list of public paths gains the three new public routes. `/auth/` is already on the idempotency user-scoped list.
- Add the new security event kinds to the security events listing: `email_verified`, `password_reset` and `password_reset_requested`. The last one is recorded only when the user exists.

R7: i18n. Add NL and EN for:
- `error.token_invalid`, `error.email_already_verified`;
- `security.event.email_verified`, `security.event.password_reset`, `security.event.password_reset_requested`.

The mail texts themselves live in the backend text module (R2), just as the 025a templates do.

R8: Tests.

| File | Covers |
|---|---|
| `auth/tests/verify_email.rs` | sign-up queues a mail; verify; reuse, expiry, email-changed; resend throttle; already verified |
| `auth/tests/password_reset.rs` | known and unknown email give the same 202 with nothing queued for unknown; throttles stay 202; confirm revokes all sessions and devices; the screening errors; reuse and expiry; TOTP still required afterwards |
| `auth/tests/login_alert.rs` | a new device queues an alert; a known device does not; none for the sign-up session |
| `auth/tests/account_mail.rs` | the body is sealed in storage; opened only to send; wiped after sent, permanent failure and the 8th retry; NL and EN |
| `api/tests/account_mail_http.rs` | the full flows over HTTP with the memory mailer, reading the token from the delivered message |

No test asserts timing.

## Edge cases

E1: Email change. A token stays valid only for the address it was issued to; after a change it is `token_invalid`. No email-change flow exists yet.

E2: Secrets at rest. Plaintext tokens exist only in memory and, sealed, in a queued body. Once delivery is final, nothing in the database can reproduce a token.

E3: Logs. No log line contains an address, a token or a body.

## Deviations
None.
