# 030b: Account Security (Auth 2027 A1b)

## Overview
Users can manage their own sign-in security. Everything works without mail.

1. **Change password.**
   - Requires the current password and is throttled per user.
   - On success, every **other** session and every **other** trusted device is ended. The current session and the device it signed in with stay.
2. **Sessions overview.** See where you are signed in, end one session, or end all others ("log out everywhere else").
3. **Trusted devices.** See them, and remove one. Removing a device takes away its lockout protection from 030a.
4. **Your security log.** The `auth_events` of your own account, newest first.

All routes work for a signed-in user without an active organization, because they use `CurrentUser`. All writes need CSRF. The new error codes get NL and EN messages.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.
- Test IPs come from the documentation ranges, and test emails are `@example.com`.

```lightjob-scope
backend/migrations/0024_account_security.sql
backend/crates/auth/src/lib.rs
backend/crates/auth/src/session.rs
backend/crates/auth/src/login.rs
backend/crates/auth/src/events.rs
backend/crates/auth/src/device.rs
backend/crates/auth/src/throttle.rs
backend/crates/auth/src/security.rs
backend/crates/auth/src/password_change.rs
backend/crates/auth/src/signup.rs
backend/crates/auth/tests/auth.rs
backend/crates/auth/tests/device.rs
backend/crates/auth/tests/throttle.rs
backend/crates/api/tests/auth_http.rs
backend/crates/auth/tests/security.rs
backend/crates/auth/tests/password_change.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/auth.rs
backend/crates/api/src/routes/security.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/security_http.rs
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

R1: Migration `0024_account_security.sql`.

**`sessions`**

| Column | Definition |
|---|---|
| `id` | uuid NOT NULL DEFAULT gen_random_uuid(), UNIQUE |
| `ip` | inet NULL |
| `user_agent` | text NULL, ≤ 200 characters |
| `device_hash` | bytea NULL: the hash of the device token used at sign-in |

**`trusted_devices`** gains `id uuid NOT NULL DEFAULT gen_random_uuid()`, UNIQUE.

**`auth_events.kind`** accepts these new values: `password_changed`, `password_change_failed`, `session_revoked`, `sessions_revoked`, `device_revoked`.

**`login_attempts.scope`** accepts the new value `password_change`.

R2: Session metadata.
- `create_session` takes the `EventContext` from 030a and stores the IP, the cut user agent and the device hash: the presented device when it was valid, otherwise the newly issued one.
- `rotate` carries `ip`, `user_agent` and `device_hash` over to the new session.
- The login and register routes pass the context. Register uses a device of `None`, and the session stores no device hash. `auth::signup` takes the context, because it creates the session.
- The existing callers and tests of `create_session` and `signup` change only mechanically, to the new signatures.
- The revoke functions in R4 take the request context, so that their events carry the IP, the user agent and the device.

R3: Change password (`auth/src/password_change.rs`).

`change_password(db, ChangePassword { user, session_token, current, new, ctx })`

**Throttle**
- Scope `password_change`, keyed per user id, at most 5 failures per 15 minutes.
- When the limit is reached, return 429 `RateLimited` without verifying, and record a `login_throttled` event.

**Errors**

| Case | Response |
|---|---|
| Wrong current password | 422, field `current_password` / `current_password_invalid` |
| New password fails `validate_password` | 422, `password` / `password_length` |
| New password equals the current one | 422, `password` / `password_unchanged` |

A wrong current password records a failure and the event `password_change_failed`.

**On success, in one transaction**
1. Store the new Argon2id hash and set `updated_at`.
2. Delete every session of the user except `session_token`.
3. Delete every trusted device of the user except the one in the current session's `device_hash`. If that is null, delete them all.
4. Clear the throttle key.
5. Record `password_changed`.

The response is 204.

R4: Security views (`auth/src/security.rs`).

**`list_sessions(db, user, current_token) -> Vec<SessionView>`**
- `SessionView` holds `id`, `created_at`, `last_seen_at`, `expires_at`, `ip` (as text), `user_agent` and `current`.
- Only sessions that have not expired and are not idle-expired. The newest `last_seen_at` comes first.

**`revoke_session_by_id(db, user, current_token, id)`**
- 404 when the session does not exist or belongs to another user.
- 409 `session_is_current` for the current session; logout is the route for that.
- Records `session_revoked`.

**`revoke_other_sessions(db, user, current_token) -> u64`**
- Records `sessions_revoked` even when the count is 0.

**`list_devices(db, user, current_device_hash) -> Vec<DeviceView>`**
- `DeviceView` holds `id`, `created_at`, `last_used_at`, `expires_at` and `current`.
- Expired devices are excluded.

**`revoke_device(db, user, id)`**
- 404 for an unknown device or another user's device.
- Records `device_revoked`.
- It **does not** end sessions.

**`list_events(db, user, before_id, limit) -> EventPage { items, next_before_id }`**
- Only the user's own events, newest first.
- `limit` is clamped to 1..=200, default 50.
- Each item holds `id`, `kind`, `created_at`, `ip`, `user_agent` and `device`.

R5: HTTP (`routes/security.rs`).

All routes use `CurrentUser`, and writes require CSRF.

| Method and path | Success |
|---|---|
| `PUT /api/v1/account/password` | 204; body `{ current_password, new_password }` |
| `GET /api/v1/account/sessions` | 200 `{ items }` |
| `DELETE /api/v1/account/sessions/{id}` | 204 |
| `POST /api/v1/account/sessions/revoke-others` | 200 `{ revoked }` |
| `GET /api/v1/account/devices` | 200 `{ items }` |
| `DELETE /api/v1/account/devices/{id}` | 204 |
| `GET /api/v1/account/security-events?before_id=&limit=` | 200 `EventPage` |

The client IP and user agent come from `api/src/client.rs` (030a), and the current device comes from the device cookie. The contract is regenerated with 7 more operations.

R6: i18n. These keys are added in both `en.ts` and `nl.ts`:
- `error.current_password_invalid`
- `error.password_unchanged`
- `error.session_is_current`

The existing i18n completeness tests keep passing.

R7: Tests.

| File | Covers |
|---|---|
| `auth/tests/password_change.rs` | every R3 rule, plus E1, E2 and E3 |
| `auth/tests/security.rs` | every R4 function; ownership (another user's ids give 404); ordering; paging |
| `api/tests/security_http.rs` | each route: success, 401, missing CSRF (403), 404 and 409 where they apply; E4 |

## Edge cases

E1: Password change keeps you in. A user has 3 sessions (A current, B, C) and 2 devices (DA, from session A, and DB).
- After a password change, only session A and device DA remain.
- The old password no longer logs in, and the new one does.

E2: Throttled change. Five wrong current passwords give 429 on the sixth attempt, even with the right password. A success, once the limit allows it, clears the counter.

E3: Same password. `new == current` gives 422 `password_unchanged`. The hash does not change, and no session is ended.

E4: Sessions over HTTP.
- After two logins from different documentation IPs, the list shows 2 sessions with exactly one marked `current`.
- Revoking the other session makes its cookie get 401.
- Revoking the current one gives 409.
- With one more non-current session, `revoke-others` returns `{ revoked: 1 }`. The security log, newest first, shows `sessions_revoked`, `session_revoked`, then each login's `login_succeeded`, together with its `device_trusted` from 030a.

## Deviations
None.
