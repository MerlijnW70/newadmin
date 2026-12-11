# 022a: Outbox and Domain Events

## Overview
Mail (025), Peppol (024), reminders (026) and integrations must react to what happens in the books, such as "invoice issued" or "payment recorded". A command and the follow-up it triggers must never drift apart. Two failures have to be impossible:
- an invoice is issued, but its mail is lost because the process crashed;
- a mail is sent, but the invoice transaction rolled back.

This job adds the **transactional outbox**:
- A command declares its **domain events**. `commands::Batch` writes them **in the same transaction** as the change and its audit row.
- A **dispatcher** in the server delivers them to registered **handlers**. Delivery is at least once, with retry, exponential backoff and a dead state. Each handler is tracked separately per event, so one failing handler never blocks or repeats another.
- Humans keep control. An organization admin can list failed (dead) deliveries and retry them.

No production handler exists yet; mail (025) adds the first. Events whose topic has no handler are marked done, so nothing piles up and no old event is ever sent later by surprise.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.
- No external network.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0029_outbox.sql
backend/crates/commands/src/lib.rs
backend/crates/commands/src/command.rs
backend/crates/commands/src/batch.rs
backend/crates/commands/src/audit.rs
backend/crates/commands/src/event.rs
backend/crates/commands/tests/events.rs
backend/crates/outbox/Cargo.toml
backend/crates/outbox/src/lib.rs
backend/crates/outbox/src/handler.rs
backend/crates/outbox/src/dispatch.rs
backend/crates/outbox/src/backoff.rs
backend/crates/outbox/src/admin.rs
backend/crates/outbox/tests/dispatch.rs
backend/crates/outbox/tests/admin.rs
backend/crates/invoicing/src/issue.rs
backend/crates/invoicing/src/credit.rs
backend/crates/invoicing/src/quote.rs
backend/crates/invoicing/src/convert.rs
backend/crates/invoicing/tests/events.rs
backend/crates/payments/src/commands.rs
backend/crates/payments/tests/events.rs
backend/crates/bank/src/commands.rs
backend/crates/proposals/src/commands.rs
backend/crates/config/src/lib.rs
backend/crates/config/src/settings.rs
backend/crates/config/src/outbox.rs
backend/crates/config/tests/outbox.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/outbox.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/outbox_http.rs
backend/crates/server/Cargo.toml
backend/crates/server/src/main.rs
backend/crates/server/src/worker.rs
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

R1: Migration `0029_outbox.sql`.

**`outbox_events`**

| Column | Definition |
|---|---|
| `id` | uuid PK |
| `tenant_id` | FK organizations |
| `topic` | text NOT NULL; lowercase dotted, for example `document.issued` |
| `subject_type` | text NULL |
| `subject_id` | uuid NULL |
| `payload` | jsonb NOT NULL |
| `audit_id` | NULL reference to the audit row of the command that emitted it |
| `created_at` | timestamptz |
| `routed_at` | timestamptz NULL; set when its deliveries are created |

**`outbox_deliveries`**

| Column | Definition |
|---|---|
| `event_id` | FK `outbox_events` ON DELETE CASCADE |
| `handler` | text |
| `status` | text CHECK in `pending`, `delivered`, `dead` |
| `attempts` | int NOT NULL DEFAULT 0 |
| `available_at` | timestamptz NOT NULL |
| `last_error` | text NULL |
| `delivered_at` | timestamptz NULL |

The primary key is `(event_id, handler)`.

**RLS and indexes**
- Both tables are tenant-scoped with RLS, like `audit_log`. Tenant transactions may insert events and read their own tenant's events and deliveries.
- The dispatcher uses the system role.
- Tenants may also update a delivery, but only from `dead` to `pending` with 0 attempts and no error, enforced by grant and policy. That is the R6 retry.
- Add indexes for the dispatcher (`status = 'pending'` by `available_at`) and for unrouted events.

R2: Domain events (`commands/src/event.rs`).
- `DomainEvent { topic: &'static str, subject: Option<(SubjectType, Uuid)>, payload: Value }`.
- `Command` gains `fn events(_output: &Self::Output) -> Vec<DomainEvent> { Vec::new() }`.
- `audit::record_with` returns the id of the audit row it inserted (`RETURNING id`), and `record` stays as it is. Do not read the id back through sequence functions such as `currval`.
- In `Batch::attempt`, after the audit row is written, every event of the output is inserted into `outbox_events` in the same transaction, linked to that audit row. When the batch rolls back, no event remains.
- Topics are constants in `commands::event::topics`.

R3: Emitting commands. Payloads carry ids and business keys only: no names, emails, addresses or free text.

| Command | Topic | Payload |
|---|---|---|
| `documents.issue` | `document.issued` | `document_id`, `kind`, `number` |
| `documents.credit_invoice` | `document.credited` | `credit_note_id`, `invoice_id`, `invoice_number` (the new credit note is a draft without a number) |
| `documents.send_quote` | `quote.sent` | `document_id`, `number` |
| `documents.accept_quote` | `quote.accepted` | `document_id`, `number` |
| `documents.convert_quote` | `quote.converted` | `quote_id`, `invoice_id` |
| `payments.record` | `payment.recorded` | `payment_id`, `document_id`, `amount_cents` (taken from the payment amount) |
| `payments.void` | `payment.voided` | `payment_id`, `document_id` |
| `bank.import_statement` | `bank.statement_imported` | `statement_id`, `transaction_count` |
| `ai.create_proposal` | `proposal.created` | `proposal_id`, `tools`: the distinct tool names of its steps, in step order |

When a command's output lacks a listed field, the command returns it in its output. The existing output types gain that field, and nothing else changes for callers.

R4: Handlers (`outbox/src/handler.rs`).
- `trait Handler: Send + Sync`:
  - `fn name(&self) -> &'static str`
  - `fn topics(&self) -> &'static [&'static str]`
  - `fn handle(&self, event: &OutboxEvent) -> impl Future<Output = Result<(), HandlerError>> + Send`, or a boxed future when that is needed for a trait object
- `HandlerError` is `Retryable(String)` or `Permanent(String)`.
- `Registry` maps topics to handlers. Handler names must be unique, and `Registry::new` rejects duplicates.
- `OutboxEvent` holds the id, tenant, topic, subject, payload and `created_at`.

R5: Dispatcher (`outbox/src/dispatch.rs`, `backoff.rs`).

**`route(db, registry)`** works in batches.
- It claims unrouted events with `FOR UPDATE SKIP LOCKED`.
- For each event it inserts one `pending` delivery per registered handler for the topic, available now, and sets `routed_at`.
- An event without handlers is routed with no deliveries.

**`deliver(db, registry, limit) -> DeliveryReport`**
- It claims due `pending` deliveries with `FOR UPDATE SKIP LOCKED`, then calls each handler outside the claiming transaction.
- The claim is protected by a lease: it sets `available_at` to `now + lease` before calling. A crashed worker's delivery therefore becomes due again, and is never lost or delivered twice concurrently.
- **Success:** status `delivered` and `delivered_at = now`.
- **Retryable error:** `attempts + 1`, `last_error`, and `available_at = now + backoff(attempts)`. After `max_attempts` the status is `dead`.
- **Permanent error:** `dead` immediately.

**`backoff(n)`** is exponential from a base and capped, with deterministic jitter derived from the delivery key. It is pure and unit-tested.

**Configuration:** `route(db, registry, batch)` and `deliver(db, registry, settings)` take the batch size, `max_attempts` and `lease` from `OutboxSettings` (R7).

`last_error` is truncated to 500 characters and never holds payload data.

R6: Admin (`outbox/src/admin.rs` and `routes/outbox.rs`). Permission `OrgManage`, tenant-scoped.

| Method and path | Purpose |
|---|---|
| `GET /api/v1/outbox/deliveries?status=dead\|pending\|delivered&limit` | Newest first, with the event topic, subject, attempts, `last_error` and timestamps. Limit 1–200, default 50. |
| `POST /api/v1/outbox/deliveries/{event_id}/{handler}/retry` | Resets a `dead` delivery to `pending` with attempts 0, available now. 409 `delivery_not_dead` otherwise, 404 when it is not in this tenant. |

Retrying is audited as command `outbox.retry_delivery`. It is a sensitive action, so it uses `RecentTenant` (030d).

R7: Settings and worker.
- `config/src/outbox.rs` reads:

  | Variable | Default | Range |
  |---|---|---|
  | `APP_OUTBOX_POLL_MS` | 1000 | 100..=60000 |
  | `APP_OUTBOX_MAX_ATTEMPTS` | 8 | 1..=50 |
  | `APP_OUTBOX_LEASE_SECS` | 60 | 5..=3600 |
  | `APP_OUTBOX_BATCH` | 50 | 1..=500 |

  Invalid values are startup errors. `.env.example` documents them.
- `server/src/worker.rs` runs `route`, then `deliver`, on each poll tick in a background task. It stops cleanly on the server's shutdown signal and logs errors without stopping the loop.
- The server starts it with an empty registry until 025.

R8: i18n. Add NL and EN for `error.delivery_not_dead`.

R9: Tests.

| File | Covers |
|---|---|
| `commands/tests/events.rs` | events are written with their audit row; a rollback leaves none; a command without events writes none |
| `invoicing/tests/events.rs` | each R3 invoicing topic and its payload keys; the payloads contain no client name or email |
| `payments/tests/events.rs` | `payment.recorded` and `payment.voided` |
| `outbox/tests/dispatch.rs` | routing with zero, one and two handlers; success; retryable error then success; dead after max attempts; permanent error goes straight to dead; one handler failing while the other succeeds (E2); lease expiry redelivers (E3); two concurrent `deliver` calls never run the same delivery twice (E4); the backoff values and cap |
| `outbox/tests/admin.rs` | list per status; retry dead; 409 when not dead; tenant isolation |
| `api/tests/outbox_http.rs` | the routes, 403 without `OrgManage`, `reauth_required` on retry when stale, 404 for another tenant |
| `config/tests/outbox.rs` | R7 |

- Unit tests for `backoff` and the registry live in `outbox/src/backoff.rs` and `outbox/src/handler.rs`.
- Every test that waits on another task, a channel or a lock is bounded by `tokio::time::timeout`, so a bug fails the test fast and never hangs the gate.
- Bank and proposal event payloads are asserted in `api/tests/outbox_http.rs`.

## Edge cases

E1: Atomicity. When a command fails after its events were queued in the batch, the rollback removes the events. When the batch commits, the events and the change are visible together.

E2: Isolated handlers. When handler A fails permanently, handler B on the same event is still delivered. Retrying A later does not re-run B.

E3: Crash during handling. A delivery claimed by a worker that never finishes becomes due again after the lease, and is delivered by the next run. Handlers must therefore be idempotent per `(event_id, handler)`: `OutboxEvent` carries the event id, which a handler uses as its own deduplication key.

E4: Concurrency. Two dispatchers running at once never hand the same pending delivery to two handler calls within the lease.

## Deviations
None.
