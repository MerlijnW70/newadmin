# 027a: Inbox upload (UBL read at once, PDF and images held for extraction)

## Overview
The document inbox from 024b gets its second source: **upload**. A user, or later the mail-in address (027c), puts a purchase invoice or receipt in the inbox. What happens next depends on the file:

| File | Handling |
|---|---|
| UBL (XML) | read at once with the 024b reader and checks, like Peppol |
| PDF, PNG or JPEG | stored as `pending_extraction`; the AI extraction that will propose its fields is 027b |

The file type is decided by its bytes, never by the client's claim. Uploading the same file twice is detected by its hash. The original file can always be downloaded again, unchanged.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.
- Never squeeze code to fit a size limit.

```lightjob-scope
backend/Cargo.lock
backend/crates/kernel/src/error.rs
backend/crates/api/src/error_response.rs
backend/crates/api/src/security.rs
backend/crates/api/tests/http.rs
backend/crates/mcp/src/call.rs
backend/migrations/0040_inbox_upload.sql
backend/crates/inbox/Cargo.toml
backend/crates/inbox/src/lib.rs
backend/crates/inbox/src/sniff.rs
backend/crates/inbox/src/upload.rs
backend/crates/inbox/src/store.rs
backend/crates/inbox/src/query.rs
backend/crates/inbox/tests/sniff.rs
backend/crates/inbox/tests/upload.rs
backend/crates/inbox/tests/store.rs
backend/crates/inbox/tests/fixtures/tiny.pdf
backend/crates/inbox/tests/fixtures/tiny.png
backend/crates/inbox/tests/fixtures/tiny.jpg
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/inbox.rs
backend/crates/api/src/routes/inbox_upload.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/inbox_http.rs
backend/crates/api/tests/inbox_upload_http.rs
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

R1: Migration `0040_inbox_upload.sql`.
- `source` allows `peppol` and `upload`.
- `status` allows `received`, `invalid` and `pending_extraction`.
- `raw` becomes nullable.
- New columns:

| Column | Definition |
|---|---|
| `file` | bytea NULL |
| `content_type` | text NULL: `application/xml`, `application/pdf`, `image/png` or `image/jpeg` |
| `file_name` | text NULL, 1..=200 |
| `uploaded_by` | user id NULL |

Checks:
- exactly one of `raw` and `file` is set;
- `upload` rows have a `content_type` and a `file_name`;
- the existing error check still holds.
- For upload rows, `raw_sha256` is the SHA-256 of the uploaded bytes, and `external_id` is its lower-case hex, so the existing unique key also deduplicates uploads per tenant.

R2: Sniffing (`sniff.rs`). `sniff(bytes) -> Option<Kind>`:

| Kind | Rule |
|---|---|
| PDF | starts with `%PDF-` |
| PNG | the 8-byte PNG signature |
| JPEG | `FF D8 FF` |
| XML | after an optional UTF-8 BOM and whitespace, starts with `<?xml` or `<` followed by a letter |

Anything else gives `None`, and the upload answers 415 `inbox_file_type_unsupported`. For this, the kernel gets a coded variant `AppError::Unsupported { code }` that renders as 415 with that code (in `error_response.rs` and the MCP error mapping in `mcp/src/call.rs`). The bare `UnsupportedMediaType` keeps its existing `unsupported_media_type` code. Error bodies already rendered from an `AppError` carry a private marker, so the outer `render_errors` pass leaves them untouched; only bare framework responses (404, 405, 408, 413, 415 without a body from `AppError`) are still rewritten. Existing tests that expect a coded error body keep passing. The request's `Content-Type` header is ignored for this decision.

R3: Upload (`upload.rs`, `routes/inbox_upload.rs`).

**Request:** `POST /api/v1/inbox/upload`, with the raw file bytes as the body (as with bank and xlsx imports), and the file name in header `X-File-Name` (percent-decoded, reduced to its last path segment, then cut to at most 200 characters). `CurrentTenant` with `DocumentsWrite`, CSRF, and `Idempotency-Key` supported.

**Limits:**
- The body limit for this route group is 10 MiB. Above it: 413 (existing handling).
- An empty body: 400 `inbox_file_empty`.
- A missing or empty `X-File-Name`: 400 `inbox_file_name_missing`.

**XML:**
- Run the 024b reader and checks. The row becomes `received` or `invalid`, with `raw` = the text and `content_type` = `application/xml`.
- Invalid UTF-8 becomes `invalid` with `inbox_xml_invalid`. Its bytes are stored in `file` (not `raw`), so it stays downloadable.
- The customer endpoint is NOT used for routing: the uploader's tenant is the tenant.
- If the customer endpoint does not match the tenant's KvK or VAT participant, add the check failure `inbox_check_customer_mismatch`. This is not a rejection.

**PDF and images:** `pending_extraction`, with `file`, `content_type` and `file_name`.

**Duplicates:** the same bytes in the same tenant give 409 `inbox_duplicate`; the error message names the existing id.

**Dependencies:** `inbox` may depend on `einvoice` for the participant lookup; `Cargo.lock` changes accordingly.

**Then:** emit `inbox.document_received` and audit `inbox.upload`, recording the file name, type, size and hash, never the content. Answer 201 with the inbox view.

R4: Reading.
- `GET /api/v1/inbox/{id}/file` returns the original bytes for upload rows, with their `content_type`, `Content-Disposition: attachment` (with the stored name, sanitized for the header), `X-Content-Type-Options: nosniff` and a `Content-Security-Policy` that includes `sandbox`. For that, the global API policy in `api/src/security.rs` becomes `default-src 'none'; frame-ancestors 'none'; sandbox` for every API response, and its expected value in `api/tests/http.rs` is updated. For Peppol rows it answers 404.
- `GET /api/v1/inbox/{id}/raw` keeps working for rows that have `raw`.
- The list and detail views gain `source`, `content_type`, `file_name` and `size`, and the status filter accepts `pending_extraction`. The AI tools from 024b keep never exposing file bytes.

R5: Contract and i18n.
- The new routes are in the contract, and the api-client is regenerated.
- Add NL and EN for `error.inbox_file_type_unsupported`, `error.inbox_file_empty`, `error.inbox_file_name_missing`, `error.inbox_duplicate`, `error.inbox_check_customer_mismatch` and `inbox.status.pending_extraction`.

R6: Tests.

| File | Covers |
|---|---|
| `inbox/tests/sniff.rs` | each signature; a BOM before XML; a text file and an empty file give `None`; a lying `Content-Type` changes nothing |
| `inbox/tests/upload.rs` | XML received; XML invalid; customer mismatch flagged; PDF, PNG and JPEG pending; a duplicate gives the existing id; the name reduced to its last segment |
| `inbox/tests/store.rs` | the new checks; the hash as `external_id`; RLS isolation |
| `api/tests/inbox_upload_http.rs` | an upload of each type over HTTP; 413, 415 and 400; the download headers; read-only gets 403 on upload; an idempotent replay |
| `api/tests/inbox_http.rs` | updated for the new fields |

The fixtures are tiny generated files with no real content.

## Edge cases

E1: A path in the name. `../../x.pdf` and `C:\x\y.pdf` are stored as `x.pdf` and `y.pdf`.

E2: Polyglot files. Only the first-bytes rule decides the type. The download always carries `nosniff` and the sandbox CSP, so a file can never run as a page.

E3: The same invoice via Peppol and via upload. These are different sources, so both are stored. Content-level duplicate detection is part of 027b.

## Deviations
None.
