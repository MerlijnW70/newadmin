# 030d: Step-Up Re-authentication for Sensitive Actions (Auth 2027 A2b)

## Overview
A stolen or unattended session must not be enough to change what matters most. Sensitive actions therefore need a **recent proof of identity**:
- a sign-in within the last 10 minutes;
- or an explicit re-authentication, which is the password, plus the second factor when 2FA is on.

Without that proof, the server answers 403 `reauth_required`. The client then asks for the password (and code), calls `POST /api/v1/account/reauth`, and retries the action.

**The sensitive actions**

| Area | Actions |
|---|---|
| Organization | change the profile (IBAN, BIC, VAT and KvK numbers, address) |
| AI | change the autonomy policy |
| Members | invite, change a role, remove a member |
| 2FA | turn 2FA off; generate new recovery codes |

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.
- Use the documentation IP ranges and `@example.com` emails.

```lightjob-scope
backend/migrations/0026_step_up.sql
backend/crates/auth/src/lib.rs
backend/crates/auth/src/session.rs
backend/crates/auth/src/login.rs
backend/crates/auth/src/mfa_login.rs
backend/crates/auth/src/reauth.rs
backend/crates/auth/src/events.rs
backend/crates/auth/src/throttle.rs
backend/crates/auth/tests/reauth.rs
backend/crates/api/src/session/extract.rs
backend/crates/api/src/session/mod.rs
backend/crates/api/src/routes/security.rs
backend/crates/api/src/routes/organization.rs
backend/crates/api/src/routes/autonomy.rs
backend/crates/api/src/routes/members.rs
backend/crates/api/src/routes/mfa.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/step_up_http.rs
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

R1: Migration `0026_step_up.sql`.
- `sessions` gains `authenticated_at timestamptz NOT NULL DEFAULT now()`. Existing rows get `created_at`.
- `auth_events.kind` gains `reauthenticated` and `reauth_failed`.
- `login_attempts.scope` gains `reauth`.

R2: Freshness in sessions.
- A session created by password login (without 2FA), by `complete_mfa`, or by register sets `authenticated_at = now()`.
- `rotate` carries `authenticated_at` over **unchanged**: switching organization is not a re-authentication.
- `SessionInfo` exposes `authenticated_at`.
- `STEP_UP_WINDOW` is 10 minutes, a public constant in `auth::reauth`.

R3: Re-authentication (`auth/src/reauth.rs`).

`reauthenticate(db, key: Option<&DataKey>, user, session_token, password, code: Option<String>, ctx)`

**Throttle:** scope `reauth`, per user, 5 failures per 15 minutes. When blocked: 429, the password is not verified, and the event is `login_throttled`.

**Checks, in order**

| Check | Failure response |
|---|---|
| The password | 422 `current_password` / `current_password_invalid` |
| When the user has confirmed TOTP: a code must be given | 422 `code` / `mfa_code_required` |
| The code, through the 030c verification (TOTP with `last_step`, or a recovery code); this needs the data key | 503 `mfa_unavailable` without the key; 422 `code` / `mfa_code_invalid` for a wrong code |

Every failure records a throttle failure and `reauth_failed`.

**On success:** set `authenticated_at = now()` on **this** session only, clear the key, and record `reauthenticated`. The response is 204.

R4: Guard (`api/src/session/extract.rs`).
- A new extractor, `RecentTenant`, does what `CurrentTenant` does. In addition, it refuses with 403 `AppError::Denied { code: "reauth_required" }` when `now - authenticated_at > STEP_UP_WINDOW`.
- `RecentUser` is the same check for `CurrentUser`.
- Both run their checks in this order: authentication (401), CSRF (403 `csrf_failed`), membership and role, then freshness.

R5: Applied to routes.

| Route | Extractor |
|---|---|
| `PUT /api/v1/organization/profile` | `RecentTenant` |
| `PUT /api/v1/ai/autonomy` | `RecentTenant` |
| `POST` invitations, `PATCH` member, `DELETE` member | `RecentTenant` |
| `POST /api/v1/account/mfa/totp/disable` | `RecentUser` |
| `POST /api/v1/account/mfa/recovery-codes` | `RecentUser` |

No other route changes. Existing tests sign in right before these calls, so they stay green unchanged.

R6: HTTP. `POST /api/v1/account/reauth` with body `{ password, code? }` returns 204. It lives in `routes/security.rs`, uses `CurrentUser` and needs CSRF. The contract gains 1 operation, and the routes in R5 document the 403 response.

R7: i18n. Add NL and EN for `error.reauth_required` and `error.mfa_code_required`.

R8: Tests.

**`auth/tests/reauth.rs`**
- Every R3 row.
- `rotate` keeping `authenticated_at`.
- E2 and E3.

**`api/tests/step_up_http.rs`**
- Each R5 route with a fresh session: it works.
- Each R5 route with a session whose `authenticated_at` the test sets back 11 minutes through the owner pool: 403 `reauth_required`.
- The same session after `/reauth`: it works.
- E1 and E4.

## Edge cases

E1: Stale session. A session signed in 11 minutes ago can still read and create invoices. Changing the IBAN gives 403 `reauth_required`. After a reauth with the right password, the same request succeeds.

E2: 2FA users need the code. With TOTP on, a reauth with only the password gives 422 `mfa_code_required`. Password plus a valid code succeeds. A used TOTP step cannot be replayed.

E3: Scope. A reauth refreshes only the calling session. Another session of the same user stays stale.

E4: Organization switch. Switching organization after 11 minutes does not make the session fresh again.

## Deviations
None.
