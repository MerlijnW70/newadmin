# 030e: Passkeys (WebAuthn) (Auth 2027 A3)

## Overview
Passkeys become a first-class way to sign in: phishing-resistant, with no password to lose. A passkey that verifies the user (biometrics or a device PIN) is **multi-factor on its own**. Signing in with one therefore needs no TOTP step, and counts as a fresh authentication for step-up (030d).

| What | How |
|---|---|
| **Register** | A signed-in user adds a passkey, named "MacBook" or "Phone". This is a sensitive action, so it requires a fresh session (030d `RecentUser`). |
| **Sign in** | A usernameless (discoverable) ceremony. The browser offers the user's passkeys for this site, and no email is typed. |
| **Re-authenticate** | A passkey ceremony also refreshes `authenticated_at`. |
| **Manage** | List, rename and remove. Removing is sensitive and uses `RecentUser`. |

The password stays as the fallback, so a user who has no passkey left can still sign in.

**Library.** The crate is `webauthn-rs`, the maintained Rust implementation from the Kanidm project. It is used with its state-serialisation feature, so that ceremony state can be stored server-side in Postgres between the start and finish requests. Tests use the project's software authenticator (`webauthn-authenticator-rs`, `SoftPasskey`) as a dev-dependency. They never use a real device or network.

**Build.** `webauthn-rs` links OpenSSL through `openssl-sys`. Linux build hosts use the system OpenSSL development package. On the Windows development machine, OpenSSL comes from the local install, configured in the user's cargo config and never in the repo. The crate is not swapped for another WebAuthn implementation, and no WebAuthn crypto is written by hand.

**Configuration.** Passkeys need the public origin of the app:
- `APP_PUBLIC_ORIGIN`, for example `https://app.example.com`;
- `APP_WEBAUTHN_RP_ID`, the effective domain, which defaults to the origin's host.

Without an origin, every passkey route answers 503 `passkeys_unavailable`. In development, `http://localhost:5180` is allowed, because WebAuthn permits localhost.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.
- Use the documentation IP ranges and `@example.com` emails.
- The origins are `https://app.example.com` and `http://localhost:5180` (the dev server, 030f).

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0027_passkeys.sql
backend/crates/config/src/lib.rs
backend/crates/config/src/settings.rs
backend/crates/config/src/webauthn.rs
backend/crates/config/tests/webauthn.rs
backend/crates/auth/Cargo.toml
backend/crates/auth/src/testing.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/routes/auth.rs
backend/crates/auth/tests/passkey_reauth.rs
backend/crates/auth/src/lib.rs
backend/crates/auth/src/passkey.rs
backend/crates/auth/src/passkey_login.rs
backend/crates/auth/src/ceremony.rs
backend/crates/auth/src/session.rs
backend/crates/auth/src/events.rs
backend/crates/auth/src/throttle.rs
backend/crates/auth/tests/passkey.rs
backend/crates/auth/tests/passkey_login.rs
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/passkeys.rs
backend/crates/api/src/session/csrf.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/contract.rs
backend/crates/api/tests/passkeys_http.rs
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
.env.example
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

R1: Configuration (`config/src/webauthn.rs`).
- `APP_PUBLIC_ORIGIN` must parse as an absolute `https` URL, or as `http` for `localhost` or `127.0.0.1` only, with no path. It becomes `WebauthnSettings { origin, rp_id, rp_name }`.
- `rp_id` defaults to the origin's host. When it is set, it must equal that host or be a registrable suffix of it.
- `rp_name` is the identity app name.
- Invalid values are startup errors. When the origin is unset, `Settings.webauthn` is `None`.
- `.env.example` documents both variables.

R2: Migration `0027_passkeys.sql`. Both tables are system-role only, with the same RLS as `login_attempts`.

**`passkeys`**

| Column | Definition |
|---|---|
| `id` | uuid PK |
| `user_id` | FK users ON DELETE CASCADE |
| `credential_id` | bytea UNIQUE NOT NULL |
| `passkey` | jsonb NOT NULL: the library's serialized passkey, with its counter and backup state |
| `name` | text NOT NULL, 1..60 |
| `created_at` | timestamptz |
| `last_used_at` | timestamptz NULL |

At most 20 per user, enforced in code with 409 `passkey_limit`.

**`webauthn_ceremonies`**

| Column | Definition |
|---|---|
| `token_hash` | bytea PK |
| `user_id` | uuid NULL; null for usernameless sign-in |
| `kind` | text CHECK in `register`, `authenticate`, `reauth` |
| `state` | jsonb NOT NULL |
| `expires_at` | timestamptz NOT NULL; 5 minutes |

**New allowed values**
- `auth_events.kind`: `passkey_registered`, `passkey_renamed`, `passkey_removed`, `passkey_login_succeeded`, `passkey_login_failed`.
- `login_attempts.scope`: `passkey`.

R3: Ceremonies (`auth/src/ceremony.rs`).
- `store(conn, kind, user, state) -> Token`, and `take(conn, token, kind) -> Option<(Option<UserId>, Value)>`. `take` deletes the row in the same statement (`DELETE … RETURNING`), so every ceremony is single-use. An expired row is treated as absent.
- `events::prune` also deletes expired ceremonies.

R4: Registration and management (`auth/src/passkey.rs`).

**`start_registration(db, settings, user) -> (Token, CreationChallengeResponse)`**
- Excludes the user's existing credentials.
- Requires resident keys and user verification.

**`finish_registration(db, settings, user, token, credential, name)`**
- Takes the ceremony and checks that it belongs to `user`.
- Verifies with the library and stores the passkey.
- Records `passkey_registered`.

**Errors**

| Case | Response |
|---|---|
| A wrong or expired ceremony | 400 `ceremony_invalid` |
| A verification failure | 422 `credential` / `passkey_invalid` |
| A credential that is already registered | 409 `passkey_exists` |

**Management**
- `list_passkeys` returns id, name, created_at and last_used_at.
- `rename_passkey` validates the name and records `passkey_renamed`.
- `remove_passkey` records `passkey_removed`.
- Another user's id gives 404.

R5: Sign-in (`auth/src/passkey_login.rs`).

**`start_login(db, settings, ip)`**
- Checks the throttle first: scope `passkey`, per IP, 20 failures per 15 minutes, then 429.
- Starts a **discoverable** authentication and returns `(Token, RequestChallengeResponse)`.

**`finish_login(db, settings, token, credential, ctx)`**
1. Take the ceremony.
2. Identify the user from the credential's user handle and credential id.
3. Load that passkey, and refuse disabled users.
4. Verify, requiring user verification.
5. Update the stored passkey's counter and backup state from the result, and set `last_used_at`.

**On success:** issue a device when none is valid; create the session with `authenticated_at = now()` and the 030b metadata; record `passkey_login_succeeded` and `login_succeeded`.

**Failure:** 401. Record a throttle failure and `passkey_login_failed`, with the user when known.

TOTP is **not** asked after a passkey sign-in.

R6: Passkey re-authentication. `start_reauth(db, settings, user)` and `finish_reauth(db, settings, user, session_token, token, credential, ctx)` run an authentication limited to the user's own credentials. On success they set `authenticated_at` on this session and record `reauthenticated`. A credential of another user fails with 401.

R7: HTTP (`routes/passkeys.rs`).

| Method and path | Access | Response |
|---|---|---|
| `POST /api/v1/auth/passkey/start` | public, CSRF-exempt | `{ ceremony, options }` |
| `POST /api/v1/auth/passkey/finish` | public, CSRF-exempt | 200 `IssuedBody` with cookies |
| `POST /api/v1/account/passkeys/register/start` | `RecentUser` | `{ ceremony, options }` |
| `POST /api/v1/account/passkeys/register/finish` | `RecentUser` | 201 `PasskeyView` |
| `GET /api/v1/account/passkeys` | `CurrentUser` | the list |
| `PATCH /api/v1/account/passkeys/{id}` | `CurrentUser` | the view; body `{ name }` |
| `DELETE /api/v1/account/passkeys/{id}` | `RecentUser` | 204 |
| `POST /api/v1/account/reauth/passkey/start` | `CurrentUser` | `{ ceremony, options }` |
| `POST /api/v1/account/reauth/passkey/finish` | `CurrentUser` | 204 |

- The two public paths are added to the CSRF exemption and to the contract test's public paths.
- Options and credentials are JSON in the WebAuthn wire format. They are documented in the contract as free-form objects.
- Every passkey route answers 503 `passkeys_unavailable` without configuration.
- The contract gains 9 operations.

R8: i18n. Add NL and EN for `error.passkeys_unavailable`, `error.ceremony_invalid`, `error.passkey_invalid`, `error.passkey_exists` and `error.passkey_limit`.

R9: Tests. They all use `SoftPasskey` with the origin `https://app.example.com`.

**Shared test helper.** `auth/src/testing.rs`, behind an `auth` cargo feature `testing` (the same pattern as `db`'s `TestDb`), wraps `SoftPasskey` for the auth and api tests. The api crate enables it as a dev-dependency feature. Passkey re-authentication tests (R6) live in `auth/tests/passkey_reauth.rs`, so every test file stays under 500 lines.

**Cookie issuing.** Passkey sign-in reuses the existing cookie and `IssuedBody` logic in `api/src/routes/auth.rs`: `issued` and `revoke_existing` become `pub(crate)`, with no other change there.

| File | Covers |
|---|---|
| `config/tests/webauthn.rs` | every R1 rule |
| `auth/tests/passkey.rs` | register, list, rename, remove, the limit, a duplicate credential, another user's ceremony, an expired ceremony; E3 |
| `auth/tests/passkey_login.rs` | E1, E2 and E4; the counter update; a disabled user; the throttle |
| `api/tests/passkeys_http.rs` | the full flow over HTTP; 401, 403 and `reauth_required` on register when stale; 404, 409 and 503 |

## Edge cases

E1: Passkey sign-in skips TOTP. A user with TOTP on and a registered passkey signs in with the passkey. The result is a session, not a 202 challenge, and `authenticated_at` is fresh.

E2: Single-use ceremonies. Replaying `finish` with the same ceremony token fails with 400 `ceremony_invalid`. A response signed for one ceremony's challenge fails verification against another ceremony.

E3: Wrong origin. A credential created by `SoftPasskey` for `https://evil.example.net` fails registration and sign-in with `passkey_invalid` / 401.

E4: Removed passkey. After `remove_passkey`, signing in with that credential gives 401, and the password still works.

## Deviations
None.
