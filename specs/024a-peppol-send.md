# 024a: Peppol send behind an access-point abstraction

## Overview
Issued invoices and credit notes can be sent over Peppol. The Dutch network setup and the access-point provider are not chosen yet. Belgium has required Peppol since 2026, and NL B2B e-invoicing is mandatory from 2030-07-01. So everything talks to an `AccessPoint` trait, which this job implements in three ways:

| Implementation | Purpose |
|---|---|
| `disabled` | the default |
| `file` | local development and end-to-end checks |
| in-memory | tests |

A real provider is a later, small job.

Sending is asynchronous and reliable, and every step is audited:
1. A command validates the document, builds the UBL (015a) and records a **transmission**. In the same transaction, it emits `peppol.transmission_queued` through the outbox (022a).
2. The first real outbox handler, `peppol.sender`, does the network work: it looks up the receiver and sends the UBL. Failures are retried with the outbox's backoff, and permanent failures are stored with a code.

There is also a read-only **reachability lookup** for a client.

AI:
- `peppol.send` is a write tool, so it always becomes a proposal. It has `auto_allowed: false`: sending is never automatic by default (019).
- `peppol.transmissions` is a read tool.

Out of scope here: receiving (024b), and any real provider or network call.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.
- Workers never call external networks.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0034_peppol.sql
backend/crates/peppol/Cargo.toml
backend/crates/peppol/src/lib.rs
backend/crates/peppol/src/participant.rs
backend/crates/peppol/src/access_point.rs
backend/crates/peppol/src/file_ap.rs
backend/crates/peppol/src/memory_ap.rs
backend/crates/peppol/src/transmissions.rs
backend/crates/peppol/src/send.rs
backend/crates/peppol/src/sender.rs
backend/crates/peppol/tests/participant.rs
backend/crates/peppol/tests/send.rs
backend/crates/peppol/tests/sender.rs
backend/crates/peppol/tests/file_ap.rs
backend/crates/commands/src/event.rs
backend/crates/einvoice/src/lib.rs
backend/crates/einvoice/src/parties.rs
backend/crates/config/src/lib.rs
backend/crates/config/src/settings.rs
backend/crates/config/src/peppol.rs
backend/crates/config/tests/peppol.rs
backend/crates/tools/Cargo.toml
backend/crates/tools/src/registry.rs
backend/crates/tools/src/peppol_tools.rs
backend/crates/tools/tests/registry.rs
backend/crates/tools/tests/peppol_tools.rs
backend/crates/tools/src/lib.rs
backend/crates/tools/tests/bank_tools.rs
backend/crates/agents/tests/resolve.rs
backend/crates/api/tests/agents_http.rs
backend/crates/api/tests/ai_tools_http.rs
backend/crates/api/tests/autonomy_http.rs
backend/crates/api/tests/oauth_http.rs
backend/crates/mcp/tests/call.rs
backend/crates/proposals/tests/autonomy.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/peppol.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/peppol_http.rs
backend/crates/api/tests/mcp_http.rs
backend/crates/server/Cargo.toml
backend/crates/server/src/main.rs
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

R1: Participant identifiers (`peppol/src/participant.rs`).

`ParticipantId { scheme, value }`. Only these ISO 6523 ICD schemes are accepted, each with its own value check:

| Scheme | Identifier | Value check |
|---|---|---|
| `0106` | NL KvK | 8 digits |
| `0190` | NL OIN | 20 digits |
| `9944` | NL VAT | `NL` + 9 digits + `B` + 2 digits |
| `0208` | BE enterprise number | 10 digits, starting with 0 or 1, with the mod-97 check: the last 2 digits are 97 − (first 8 mod 97) |
| `9925` | BE VAT | `BE` + a valid 0208 value |

- Parsing accepts `scheme:value` and `iso6523-actorid-upis::scheme:value`.
- Values are compared case-insensitively and stored upper-case.
- `Display` gives `iso6523-actorid-upis::scheme:value`.
- Error codes: `peppol_scheme_unsupported` and `peppol_identifier_invalid`.

`einvoice::parties` keeps its current derivation of an endpoint from KvK or VAT. It exports that derivation as `participant_for(coc, vat) -> Option<(scheme, value)>`, renamed from `endpoint`,, which `peppol` uses so the receiver always equals the UBL `EndpointID`.

R2: Access point (`access_point.rs`).

```rust
trait AccessPoint: Send + Sync {
    fn lookup(&self, receiver: &ParticipantId) -> BoxFuture<Result<Reachability, ApError>>;
    fn send(&self, envelope: &Envelope) -> BoxFuture<Result<Receipt, ApError>>;
}
```

| Type | Fields |
|---|---|
| `Reachability` | `Reachable { document_types: Vec<String> }` or `NotRegistered` |
| `Envelope` | `transmission_id`, `sender`, `receiver`, `document_type`, `process`, `ubl: String` |
| `Receipt` | `message_id: String` |
| `ApError` | `Retryable(code)` or `Permanent(code)` |

- The document type is the Peppol BIS Billing 3.0 invoice or credit note identifier.
- The process is `urn:fdc:peppol.eu:2017:poacc:billing:01:1.0`.
- Implementations:
  - `DisabledAccessPoint`: every call is `Permanent("peppol_disabled")`.
  - `MemoryAccessPoint` (in `memory_ap.rs`, public so `api` and `tools` tests can use it): it has a set of registered participants, a list of sent envelopes, and a scripted failure queue.
  - `FileAccessPoint` (`file_ap.rs`):
    - `lookup` reads `<dir>/participants.txt`, one `scheme:value` per line; `#` lines and blank lines are ignored. Listed participants are reachable for both document types.
    - `send` writes `<dir>/sent/<transmission_id>.xml` atomically (temporary file, then rename) and returns message id `file-<transmission_id>`.
    - A missing directory gives `Permanent("peppol_file_dir_missing")`.
    - A missing `participants.txt` means no participants are registered, so every lookup is `NotRegistered`.
    - Any other I/O failure gives `Retryable("peppol_file_io_failed")`.

R3: Config (`config/src/peppol.rs`).

| Variable | Meaning |
|---|---|
| `APP_PEPPOL_MODE` | `disabled` (default) or `file` |
| `APP_PEPPOL_DIR` | required when the mode is `file`; it must be an existing directory at startup |

`server/src/main.rs` builds the access point from these and registers `peppol.sender` in the outbox `Registry`, replacing `Registry::empty()`. `.env.example` documents both variables.

R4: Migration `0034_peppol.sql`: table `peppol_transmissions`, tenant-scoped with RLS like the other tenant tables.

| Column | Definition |
|---|---|
| `id` | uuid PK |
| `tenant_id` | the tenant |
| `document_id` | FK documents |
| `receiver_scheme` | text |
| `receiver_value` | text |
| `document_type` | text |
| `ubl_sha256` | bytea |
| `ubl` | text |
| `status` | `queued`, `sent`, `failed` or `not_registered` |
| `message_id` | text NULL |
| `error_code` | text NULL |
| `attempts` | int, default 0 |
| `created_at` | timestamptz |
| `updated_at` | timestamptz |
| `sent_at` | timestamptz NULL |

- A second table, `peppol_transmission_events`, is append-only and tenant-scoped with RLS. It holds `id` (bigserial), `tenant_id`, `transmission_id` (FK), `attempt` (int), `from_status`, `to_status`, `error_code` NULL and `at`. The app role is granted only INSERT and SELECT on it.
- A partial unique index on `(tenant_id, document_id) WHERE status IN ('queued','sent')` stops two live transmissions of the same document.

R5: Command `SendViaPeppol { document_id }` (`send.rs`), named `peppol.send`, with permission `InvoicesIssue`.
- The document must be an issued invoice or credit note. Otherwise `einvoice`'s existing `not_exportable_*` errors apply.
- `einvoice` must export it, and `peppol_endpoint_missing` must be false. If it is true, answer 409 `peppol_receiver_missing`.
- The seller's participant must parse. Otherwise 409 `peppol_sender_invalid`.
- A live transmission for this document gives 409 `peppol_already_sent`.
- It inserts a `queued` transmission holding the exact UBL and its SHA-256, and emits `peppol.transmission_queued` with the transmission id as payload and subject `(Document, id)`.
- Audit: `peppol.send`, with the receiver and the document type in the output.
- It returns the transmission view: `{ id, document_id, receiver, document_type, status, message_id, error_code, attempts, created_at, sent_at }`.

R6: Handler `peppol.sender` (`sender.rs`), for topic `peppol.transmission_queued`.

It loads the transmission; one that is no longer `queued` is a no-op. Then:
1. It increments `attempts` and calls `lookup`:
   - `NotRegistered`: status `not_registered`, error code `peppol_not_registered`. The handler returns Ok, because retrying will not help.
   - Reachable, but without the document type: status `failed`, code `peppol_document_type_unsupported`.
   - Errors from `lookup` are handled exactly like errors from `send` (below).
2. It calls `send`:
   - Ok: status `sent`, with `message_id` and `sent_at`.
   - `Retryable(code)`: store `error_code` and keep status `queued`. Return `HandlerError::Retryable`, so the outbox backs off.
   - `Permanent(code)`: status `failed` with the code.

Every attempt appends a row to `peppol_transmission_events` (R4) with the old and new status and the error code. The handler is not a user action, so it writes no `audit_log` row; the user's `peppol.send` command is the audited act. The handler runs under the tenant's RLS.

R7: API (`routes/peppol.rs`). All routes are in the contract, and the api-client is regenerated.

| Route | Access | Answer |
|---|---|---|
| `POST /api/v1/documents/{id}/peppol` | `CurrentTenant`, CSRF; supports `Idempotency-Key` (022b) | 201 with the transmission view |
| `GET /api/v1/documents/{id}/peppol` | `DocumentsRead` | the transmissions of that document, newest first |
| `GET /api/v1/clients/{id}/peppol` | `ClientsRead` | `{ participant: string \| null, reachability: "reachable" \| "not_registered" \| "unknown", document_types }` |

The client lookup calls `AccessPoint::lookup` outside any transaction, with a 5-second timeout:
- no KvK or VAT number: `participant: null` and `unknown`;
- `Permanent` or `Retryable` errors, or the timeout: `unknown`.

R8: AI tools (`tools/src/peppol_tools.rs`), registered in `registry.rs`.
- `peppol.send` (Write, `InvoicesIssue`, `auto_allowed: false`), with input `{ document_id }`. It runs `SendViaPeppol` and therefore always becomes a proposal.
- `peppol.transmissions` (Read, `DocumentsRead`), with input `{ document_id }`.
- MCP `tools/list` shows them according to scope, as for all tools.
- `tools/src/lib.rs` declares the module. The new tools come last in the registry. Existing tests that count or list tools only get their expected values updated: 29 tools, 8 read tools, 7 read tools for the read-only role, and 21 write tools.

R9: i18n. Add NL and EN for every new user-facing code:
- `error.peppol_scheme_unsupported`, `error.peppol_identifier_invalid`;
- `error.peppol_receiver_missing`, `error.peppol_sender_invalid`, `error.peppol_already_sent`;
- `error.peppol_disabled`, `error.peppol_not_registered`, `error.peppol_document_type_unsupported`, `error.peppol_file_dir_missing`, `error.peppol_file_io_failed`;
- `peppol.status.queued`, `peppol.status.sent`, `peppol.status.failed`, `peppol.status.not_registered`.

R10: Tests.

| File | Covers |
|---|---|
| `peppol/tests/participant.rs` | each scheme accepted and rejected, the BE mod-97 check, both input forms, `Display` |
| `peppol/tests/file_ap.rs` | the `participants.txt` lookup, the atomic write of `sent/`, the missing directory |
| `peppol/tests/send.rs` | every R5 check, the queued row and its event in one transaction (a rollback leaves neither), the partial unique index, the audit row |
| `peppol/tests/sender.rs` | an event row per attempt; sent; not registered; unsupported document type; retryable then sent on the next attempt; permanent failure; no-op when not queued; tenant isolation |
| `api/tests/peppol_http.rs` | POST then the outbox tick then GET shows `sent` with the memory access point; idempotent replay; the client lookup in all three outcomes; 403 for the read-only role on POST |
| `tools/tests` and `mcp_http.rs` | the two new tools in the registry and in `tools/list` |

All identifiers are fictional but valid in form, for example KvK `12345678`. BE numbers are computed to pass mod-97 in the test itself. IBANs are only BE68539007547034, DE89370400440532013000 or FR1420041010050500013M02606.

## Edge cases

E1: The UBL is frozen. The transmission stores the exact UBL bytes it sends. A later change to the client's details never changes what is (re)sent.

E2: Retry after a crash. A transmission that stays `queued` because the worker died is picked up again by the outbox lease. `attempts` counts every try.

E3: Credit note. A credit note uses the credit note document type and is sent the same way.

E4: Re-send after failure. After `failed` or `not_registered`, a new `peppol.send` is allowed, because the partial index only covers live rows. It creates a new transmission.

## Deviations
None.
