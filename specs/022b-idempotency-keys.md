# 022b: Idempotency Keys

## Overview
Agents (MCP, 023), integrations and flaky mobile connections retry requests. A retried "record payment" or "issue invoice" must never take effect twice. Following the established pattern (Stripe, and the IETF `Idempotency-Key` header draft):
- A client sends `Idempotency-Key: <unique value>` with a mutating request.
- The server **remembers the outcome per key**. A retry with the same key and the same request gets the **same response back**, without running anything again.

**What makes this structural rather than best effort:** the key is linked to the command **in the same database transaction as the effect**.
- The middleware claims the key before the handler runs.
- `commands::Batch` marks the claim as "effect committed" inside the transaction that commits the change.
- The response is stored after the handler finishes.

So after a crash, the server always knows whether the effect happened, and never runs it twice.

| State of the key | Same request again | Different request, same key |
|---|---|---|
| completed (response stored) | replay the stored status and body, with header `Idempotent-Replayed: true` | 422 `idempotency_key_reused` |
| in progress, within the lease | 409 `idempotency_in_progress` | 422 `idempotency_key_reused` |
| in progress, lease expired, effect **not** committed | the claim is taken over and the request runs | 422 `idempotency_key_reused` |
| in progress, lease expired, effect committed, no stored response (crash window) | 409 `idempotency_outcome_unknown`, with the audit reference so the client can read the resulting state | 422 `idempotency_key_reused` |

Without the header, requests behave exactly as today. The key is optional.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.

```lightjob-scope
backend/migrations/0030_idempotency.sql
backend/crates/commands/Cargo.toml
backend/crates/commands/src/lib.rs
backend/crates/commands/src/batch.rs
backend/crates/commands/src/idempotency.rs
backend/crates/commands/tests/idempotency.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/error_response.rs
backend/Cargo.lock
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
backend/crates/api/src/idempotency/mod.rs
backend/crates/api/src/idempotency/store.rs
backend/crates/api/src/idempotency/middleware.rs
backend/crates/api/tests/idempotency_http.rs
backend/crates/auth/src/events.rs
backend/crates/server/src/main.rs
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

R1: Migration `0030_idempotency.sql` creates `idempotency_keys`. It is tenant-scoped with RLS like `outbox_events`, with a unique index on `(tenant_id, user_id, key)` and an index on `expires_at`.

| Column | Definition |
|---|---|
| `id` | uuid PK |
| `tenant_id` | FK organizations |
| `user_id` | FK users |
| `key` | text, 1..=255 |
| `fingerprint` | bytea, 32 bytes |
| `status` | text CHECK in `in_progress`, `completed` |
| `locked_until` | timestamptz |
| `effect_committed_at` | timestamptz NULL |
| `audit_id` | NULL reference to the audit row |
| `response_status` | int NULL |
| `response_headers` | jsonb NULL; only `content-type` and `location` |
| `response_body` | bytea NULL |
| `created_at` | timestamptz |
| `expires_at` | timestamptz; `created_at + 24h` |

R2: Request-scoped claim (`commands/src/idempotency.rs`).
- A tokio task-local `IDEMPOTENCY: Option<IdempotencyClaim { id: Uuid }>` is scoped by the middleware around the handler future.
- `commands::idempotency::scope(claim, future)` and `current() -> Option<IdempotencyClaim>` are the only accessors.

R3: Marking the effect (`commands/src/batch.rs`).
- In `Batch::commit`, before the transaction commits and when a claim is current, run `UPDATE idempotency_keys SET effect_committed_at = now(), audit_id = <last audit id of this batch>` for the claim, inside the same tenant transaction.
- The update runs only if `effect_committed_at` is still null. If no row is affected, the batch fails with 409 `idempotency_in_progress` and rolls back. This protects against a concurrent takeover.
- `execute` and every `Batch` user, including proposal approval, go through this path. No other code changes in the commands crate.

R4: Middleware (`api/src/idempotency/`).

**Where it applies**
- It applies to `POST`, `PUT`, `PATCH` and `DELETE` on the tenant API: every route that resolves `CurrentTenant` or `RecentTenant`.
- The header is rejected with 400 `idempotency_not_supported` on `/api/v1/auth/*`, `/api/v1/account/*` (including reauth, password, locale, MFA and passkey routes) and `/api/v1/invitations/*`. These are user-scoped, have no tenant effect, and never pass through `commands::Batch`, so R3 cannot mark their effect.
- The key must be 1..=255 visible ASCII characters, otherwise 400 `idempotency_key_invalid`.
- The tenant and user come from the session. The middleware resolves the session the same way `CurrentTenant` does, so an unauthenticated request still gets 401 first.

**Fingerprint**
- SHA-256 over the method, the path with its query, and the body bytes.
- The body is buffered within the existing body limit of the route group, so the middleware sits inside each group's body-limit layer.

**Claim**
- Claim in its own committed transaction: `INSERT … ON CONFLICT (tenant_id, user_id, key) DO NOTHING`. If there is a conflict, `SELECT … FOR UPDATE` and apply the table in the overview.
- Takeover sets a new `locked_until`, without changing the fingerprint.
- The lease is the request timeout of the route group plus 30 seconds.

**After the handler**
- A 2xx or 4xx response has its status, the allowed headers and the body (at most 1 MiB) stored, and the row becomes `completed`.
- A body over 1 MiB is not stored. The row is still completed, and a replay answers 409 `idempotency_replay_unavailable`.
- A 5xx response with no effect committed deletes the row, so the client may retry. A 5xx response with the effect committed is stored like any other response.
- Replays add `Idempotent-Replayed: true`. A replay is byte-identical to the stored response, including the original `request_id`. `error_response::render_errors` passes a response with that header through unchanged.
- The 409 `idempotency_outcome_unknown` carries `audit_id`: `ErrorDetail` gains an optional `audit_id` field, which is omitted when absent. The contract and api-client are regenerated.
- The fingerprint uses the workspace `sha2` crate, so `Cargo.lock` changes accordingly.

**Order**
- The middleware is layered inside each route group in `api/src/lib.rs` (`group()`): timeout, then body limit, then idempotency, then `render_errors`, then the handler. A stored 4xx body is the real JSON error body.
- The CSRF check runs before the middleware.
- Replays never run the handler.

R5: Retention. `auth::events::prune`, which already runs on a schedule, also deletes `idempotency_keys` past `expires_at`.

R6: i18n. Add NL and EN for:
- `error.idempotency_key_reused`
- `error.idempotency_in_progress`
- `error.idempotency_outcome_unknown`
- `error.idempotency_replay_unavailable`
- `error.idempotency_key_invalid`
- `error.idempotency_not_supported`

R7: Tests.

| File | Covers |
|---|---|
| `commands/tests/idempotency.rs` | R3: the effect is marked in the same transaction; a rollback leaves it unmarked; a concurrent takeover makes the commit fail |
| `api/tests/idempotency_http.rs` | `payments.record` and `documents.issue` replayed with the same key: one effect, an identical body and the replay header; a different body gives 422; a parallel duplicate gives 409 in progress; every invalid or unsupported case; no header behaves as today; keys are scoped per user and per tenant; E1–E4 |

Tests that wait on concurrent requests are bounded with `tokio::time::timeout`.

## Edge cases

E1: Retry after a timeout before the response. The first request's effect committed, and its response was stored after a slow handler. A retry within 24 hours gets the stored response. The payment exists exactly once.

E2: Crash before commit. Simulate this with a claim whose lease has expired and whose effect is not committed. The retry runs the command, and exactly one effect results.

E3: Crash after commit, before the response was stored. Simulate this with an expired lease, a committed effect and no response. The retry gets 409 `idempotency_outcome_unknown` with the audit id, and nothing runs again.

E4: The same key from two different users, or in two organizations, are independent keys.

## Deviations
None.
