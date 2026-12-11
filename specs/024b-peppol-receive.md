# 024b: Peppol receive into the document inbox

## Overview
Invoices and credit notes that suppliers send over Peppol land in a new, tenant-scoped **document inbox**. 027 later adds upload and email-in to the same inbox, so the table is not Peppol-specific (`source = 'peppol'`).

Receiving works through the same `AccessPoint` abstraction as 024a:
1. A background poller fetches inbound messages.
2. It routes each message to the organization whose KvK or VAT participant matches the receiver.
3. It parses the UBL safely and runs deterministic checks.
4. It stores the result idempotently, emits `inbox.document_received` through the outbox, and acknowledges the message.

A message that cannot be routed is recorded and acknowledged, so it never loops.

This is a read-only arrival. Nothing is booked or paid; that is the job of the later AI and purchase steps (027), always as a proposal.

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
backend/migrations/0035_inbox.sql
backend/crates/peppol/Cargo.toml
backend/crates/peppol/src/lib.rs
backend/crates/peppol/src/access_point.rs
backend/crates/peppol/src/file_ap.rs
backend/crates/peppol/src/memory_ap.rs
backend/crates/peppol/src/inbound.rs
backend/crates/peppol/src/routing.rs
backend/crates/peppol/tests/inbound.rs
backend/crates/peppol/tests/file_ap.rs
backend/crates/inbox/Cargo.toml
backend/crates/inbox/src/lib.rs
backend/crates/inbox/src/ubl_read.rs
backend/crates/inbox/src/checks.rs
backend/crates/inbox/src/store.rs
backend/crates/inbox/src/query.rs
backend/crates/inbox/tests/ubl_read.rs
backend/crates/inbox/tests/checks.rs
backend/crates/inbox/tests/store.rs
backend/crates/inbox/tests/fixtures/supplier-invoice.xml
backend/crates/inbox/tests/fixtures/supplier-credit-note.xml
backend/crates/commands/src/event.rs
backend/crates/config/src/peppol.rs
backend/crates/config/tests/peppol.rs
backend/crates/tools/Cargo.toml
backend/crates/tools/src/lib.rs
backend/crates/tools/src/registry.rs
backend/crates/tools/src/inbox_tools.rs
backend/crates/tools/tests/registry.rs
backend/crates/tools/tests/bank_tools.rs
backend/crates/tools/tests/inbox_tools.rs
backend/crates/tools/tests/peppol_tools.rs
backend/crates/agents/tests/resolve.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/inbox.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/inbox_http.rs
backend/crates/api/tests/agents_http.rs
backend/crates/api/tests/ai_tools_http.rs
backend/crates/api/tests/autonomy_http.rs
backend/crates/api/tests/oauth_http.rs
backend/crates/api/tests/mcp_http.rs
backend/crates/mcp/tests/call.rs
backend/crates/proposals/tests/autonomy.rs
backend/crates/server/Cargo.toml
backend/crates/server/src/main.rs
backend/crates/server/src/inbound.rs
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

R1: Access point inbound (`access_point.rs`).

`AccessPoint` gains two methods:
- `fetch_inbound(&self, limit: usize) -> BoxFuture<Result<Vec<InboundMessage>, ApError>>`
- `ack(&self, message_id: &str) -> BoxFuture<Result<(), ApError>>`

`InboundMessage { message_id, ubl: String }`. The sender, the receiver and the document type are read from the UBL itself (R3), so the message carries no unverified envelope fields.

Implementations:
- **`DisabledAccessPoint`:** `fetch_inbound` returns an empty list.
- **`MemoryAccessPoint`:** a queue, plus the list of acked ids.
- **`FileAccessPoint`:**
  - It reads up to `limit` files from `<dir>/inbox/*.xml`, in name order. The message id is the file name.
  - `ack` moves the file to `<dir>/inbox/processed/`.
  - A file over 10 MiB is still returned, so that R4 can reject it with a code and ack it.

R2: Config. `APP_PEPPOL_POLL_SECS` defaults to 60, with range 5..=3600. It goes in `config/src/peppol.rs` and `.env.example`.

R3: Safe UBL reading (`inbox/src/ubl_read.rs`). Use `quick-xml`, which does not expand entities. Read a Peppol BIS Billing 3.0 `Invoice` or `CreditNote` into `ReadDocument`:

| Field | Source |
|---|---|
| `kind` | `invoice` or `credit_note` |
| `number` | the document number |
| `issue_date` | the issue date |
| `due_date` | optional |
| `currency` | the document currency |
| `supplier` | `{ name, vat, coc, endpoint: (scheme, value) }` |
| `customer_endpoint` | `(scheme, value)` |
| `buyer_reference` | optional |
| `payee_iban` | optional |
| `lines` | `{ description, quantity (decimal string), line_extension_cents }` |
| `line_extension_cents` | |
| `tax_exclusive_cents` | |
| `tax_cents` | |
| `tax_inclusive_cents` | |
| `payable_cents` | |

Rejections, each with its own code:

| Condition | Code |
|---|---|
| Any `<!DOCTYPE` | `inbox_xml_doctype` |
| Input over 10 MiB | `inbox_too_large` |
| Malformed XML | `inbox_xml_invalid` |
| Another root element | `inbox_unsupported_document` |
| A missing required field | `inbox_field_missing`, with the element path in the detail |
| A date that is not a valid `YYYY-MM-DD` calendar date, or a quantity that is not a plain decimal | `inbox_field_invalid`, with the element path in the detail |
| An amount with more than 2 decimals | `inbox_amount_invalid` |

R4: Deterministic checks (`checks.rs`). The result is a list of failed check codes, possibly empty:

| Check | Code when it fails |
|---|---|
| The sum of the line amounts equals `line_extension_cents` | `inbox_check_line_sum` |
| `tax_exclusive_cents + tax_cents == tax_inclusive_cents` | `inbox_check_tax_sum` |
| `payable_cents <= tax_inclusive_cents` | `inbox_check_payable` |
| `payee_iban`, when present, passes ISO 13616 mod-97 | `inbox_check_iban` |
| The currency is an ISO 4217 code of 3 upper-case letters | `inbox_check_currency` |

Failed checks do not reject the document. They are stored, so a human sees them.

R5: Migration `0035_inbox.sql`, table `inbox_documents`, tenant-scoped with RLS.

| Column | Definition |
|---|---|
| `id` | uuid PK |
| `tenant_id` | the tenant |
| `source` | `peppol` |
| `external_id` | text |
| `raw` | text |
| `raw_sha256` | bytea |
| `status` | `received` or `invalid` |
| `error_code` | text NULL |
| `check_failures` | text[] |
| `kind` | NULL |
| `number` | NULL |
| `issue_date` | NULL |
| `due_date` | NULL |
| `currency` | NULL |
| `supplier_name` | NULL |
| `supplier_vat` | NULL |
| `supplier_coc` | NULL |
| `sender_scheme` | NULL |
| `sender_value` | NULL |
| `payee_iban` | NULL |
| `tax_exclusive_cents` | NULL |
| `tax_cents` | NULL |
| `tax_inclusive_cents` | NULL |
| `payable_cents` | NULL |
| `lines` | jsonb |
| `received_at` | timestamptz |

- `UNIQUE (tenant_id, source, external_id)`.
- A second table, `peppol_unroutable`, is system-scoped: `id`, `message_id` UNIQUE, `receiver_scheme` NULL, `receiver_value` NULL, `reason`, `raw_sha256`, `at`.

R6: Routing and storing (`peppol/src/routing.rs`, `inbound.rs`, `inbox/src/store.rs`).

`poll_once(db, ap, limit)` fetches the messages. For each message:
1. Read the UBL.
   - If reading fails before the customer endpoint is known, record it as unroutable with reason `inbox_unreadable`, then ack.
2. Route through `system_tx`: find organizations whose `coc_number` (scheme 0106) or `vat_number` (9944) equals the customer endpoint, case-insensitively.
   - Zero matches: unroutable, `peppol_receiver_unknown`.
   - More than one match: unroutable, `peppol_receiver_ambiguous`.
   - Then ack.
3. In the tenant's transaction:
   - Insert the inbox document: `received` with any check failures, or `invalid` with the read error code when reading failed after routing.
   - Emit `inbox.document_received` with the inbox id.
   - Commit, then ack.
4. A duplicate `external_id` is a no-op insert; the message is still acked.
5. An ack failure leaves the message to be fetched again, and the unique key makes that safe.

Logging and errors:
- Each message is logged with its message id and outcome only, never content.
- An `ApError::Retryable` from `fetch_inbound` ends the round. The poller tries again at the next interval.

`server/src/inbound.rs` runs `poll_once` every `APP_PEPPOL_POLL_SECS`, unless the mode is `disabled`. It shuts down with the server, like the outbox worker.

R7: API (`routes/inbox.rs`), with `DocumentsRead`, in the contract, and the api-client regenerated.

| Route | Answer |
|---|---|
| `GET /api/v1/inbox` | a list, newest first, filterable by `status`, with cursor pagination like the other lists |
| `GET /api/v1/inbox/{id}` | every parsed field, the check failures and the lines |
| `GET /api/v1/inbox/{id}/raw` | the stored UBL as `application/xml`, with `Content-Disposition: attachment` and `X-Content-Type-Options: nosniff` |

R8: AI tools (`inbox_tools.rs`). Both are reads with `DocumentsRead`:
- `inbox.list`, with input `{ status? }`;
- `inbox.get`, with input `{ id }`.

They never expose `raw`. Existing tests that count or list tools only get their expected values updated, including the `names[27..29]` slice in `tools/tests/peppol_tools.rs`: 31 tools, 10 read tools, 9 read tools for the read-only role, 21 write tools.

R9: i18n. Add NL and EN for every code in R3, R4 and R6, and for `inbox.status.received` and `inbox.status.invalid`.

R10: Tests.

| File | Covers |
|---|---|
| `inbox/tests/ubl_read.rs` | the invoice and credit note fixtures; DOCTYPE, the billion-laughs payload, size and malformed XML rejected; a missing field gives its path |
| `inbox/tests/checks.rs` | each check passing and failing |
| `inbox/tests/store.rs` | idempotent insert, RLS isolation, the event in the same transaction |
| `peppol/tests/inbound.rs` | routing by KvK and by VAT; unknown and ambiguous receivers; unreadable input; duplicate delivery; ack after commit; an ack failure followed by a refetch stays single; a retryable fetch |
| `peppol/tests/file_ap.rs` | the inbox read order and the move to `processed/` |
| `api/tests/inbox_http.rs` | list, filter, detail and raw headers; tenant isolation; read-only access |
| tool and MCP tests | the two new tools |

Fixtures use fictional parties: KvK 12345678, BE VAT computed to pass mod-97, `@example.com`, and the IBAN BE68539007547034 or DE89370400440532013000.

## Edge cases

E1: XML bombs. Entity expansion never happens. A DOCTYPE is rejected before any parsing work.

E2: Spoofed receiver. Routing only uses the UBL customer endpoint and exact matches on the organization identifiers. Nothing is ever stored for an organization that does not match.

E3: Same supplier invoice twice. Two different message ids with the same supplier and number are both stored. Duplicate detection by content belongs to 027.

E4: A credit note keeps its amounts positive, with `kind = credit_note`.

## Deviations
None.
