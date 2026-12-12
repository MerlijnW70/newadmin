# 033: Enumeration-safe sign-up (A4)

## Overview
Today `POST /api/v1/auth/register` answers **409 `email_taken`** for an address that already has an account, and **201 with a session** for a new one. Anyone can use that difference to find out which email addresses have an account. This is user enumeration, which OWASP ASVS V2/V3 forbids.

From now on, when outbound mail is configured, sign-up behaves **identically for new and existing addresses**: the same status, the same body, no session and comparable work.

| Address | What happens |
|---|---|
| New | The account is created unverified, together with its organization and owner membership, and a verification mail is queued. The user verifies, then signs in. |
| Existing | **Nothing** about that account changes. A new mail kind, `signup_existing`, tells the owner of the address that someone tried to create an account with it, with links to sign in and to reset the password. The submitted password is discarded. |

Without outbound mail (`mail_setup` returns `None`, a single-user self-host), there is no channel to tell the user anything. In that mode the current behaviour stays, documented as such: 201 with a session, and 409 `email_taken`.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only (`@example.com`).
- NL and EN for every user-facing text.
- Never squeeze code to fit a size limit.

```lightjob-scope
backend/migrations/0045_signup_existing_mail.sql
backend/crates/auth/src/signup.rs
backend/crates/auth/src/account_mail.rs
backend/crates/auth/src/account_mail_text.rs
backend/crates/auth/src/lib.rs
backend/crates/auth/src/events.rs
backend/crates/auth/src/throttle.rs
backend/crates/evals/src/world.rs
packages/logic/src/form.ts
packages/logic/test/contracts.test-d.ts
packages/design-web/test/register.test.tsx
packages/design-web/test/helpers.tsx
backend/crates/auth/tests/**
backend/crates/api/src/routes/auth.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/**
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
packages/logic/src/register.ts
packages/logic/test/register.test.tsx
packages/design-web/src/auth/RegisterForm.tsx
packages/design-web/src/auth/**
apps/web/src/AuthScreen.tsx
apps/web/test/**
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

R1: Migration `0045`. The `account_mails.kind` CHECK constraint is widened with `signup_existing`, and `MailKind::SignupExisting` is added (`as_str` "signup_existing").

R2: `auth::signup` with mail configured (`Some(MailSetup)`).
1. Validation and password screening run **first and identically** for both cases. A 422 depends only on the input, never on whether the address exists.
2. The password is hashed in both cases, so the expensive work is the same.
3. **New address:** create the user, credentials, organization and owner membership exactly as today, and queue the verification mail. **No session** is created.
4. **Existing address:** write nothing to `users`, `user_credentials`, `organizations` or `memberships`. Queue a `signup_existing` mail to that address in the existing user's locale, limited per address with its own throttle scope, `signup_existing`: at most 3 queued per 24 hours. It uses the same `login_attempts` mechanism as the verification resend, keyed on the normalized address, and widens the scope CHECK in 0045. The window differs on purpose: the verification resend allows 3 per hour, but an unsolicited mail to someone else's address needs a stricter limit. Beyond that, nothing is queued, and the result is still identical.
5. Both cases record an auth event, `signup_requested`, with the address and IP, never the password. Widen the auth events CHECK in the same migration if needed. The event must not let an API caller tell the cases apart; only the owner's own security log may show it.
6. The return type expresses the two modes: `SignupOutcome::Pending` (mail mode, either case) or `SignupOutcome::SignedIn(SignupResult)` (no-mail mode).

R3: `auth::signup` without mail keeps today's behaviour exactly, including `email_taken`.

R4: `POST /api/v1/auth/register`.

| Outcome | Response |
|---|---|
| `Pending` | **202** with an empty body and no session cookies. A session the caller already had is still revoked, as today. |
| `SignedIn` | 201 with a session, as today |

`signup_disabled` stays as it is. The OpenAPI contract documents both 201 and 202, with each mode explained. Regenerate the contract and `schema.d.ts`.

R5: The `signup_existing` mail text (`account_mail_text.rs`), NL and EN.
- It says that someone tried to create an account with this address.
- It says that nothing was changed, and that if this was not you, you can ignore it.
- It gives a sign-in link (`{origin}/login`) and a reset link (`{origin}/reset-password`), built the same way as the existing links.
- It contains no token.

R6: The web flow (`logic/register.ts`, `RegisterForm`, `AuthScreen`).
- On 202, the form shows a "check your email" state, in NL and EN. The copy is the **same for both cases**: "If this address can be used, we've sent you an email. Open it to continue." It also offers a link back to sign-in.
- On 201, keep today's signed-in flow.
- Update the existing logic and web tests.

R7: Tests.

| Level | Covers |
|---|---|
| `auth/tests` | new address in mail mode creates an unverified account, queues a verification mail and creates no session; existing address in mail mode changes no rows (counts and the password hash unchanged), queues `signup_existing` in the user's locale, and the limit of 3 per 24 hours holds; validation behaves identically in both cases; no-mail mode is unchanged (201 path and `email_taken`) |
| `api/tests` | in mail mode, the responses for new and existing addresses are **byte-identical** (status, headers apart from date and request id, and body), with no `Set-Cookie` for a session; the new account verifies through the mail link and then signs in; existing tests that registered with mail enabled and expected a session move to verify-then-login |
| logic and web | the 202 state renders the neutral copy; the 201 path is unchanged |

## Edge cases

E1: A sign-up for an address that has an account which is **not yet verified**. It is treated as an existing address: nothing changes, and a `signup_existing` mail is queued. The mail text covers this case as well.

E2: Case and whitespace. " Ann@Example.com " and "ann@example.com" are the same address (the existing `normalize_email`).

E3: Concurrent sign-ups for the same new address. Exactly one account results, and both callers get the same 202.

## Deviations
None.
