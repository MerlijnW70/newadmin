# 027c: AI extraction for inbox documents (small model first, escalate, always a proposal)

## Overview
A PDF or image in the inbox (`pending_extraction`) can be read by AI on request. The result is never written directly. It becomes a **proposal** with a single step, `inbox.record_fields` (027b). A person approves it, edits it, or rejects it. The manual path (027b) stays available the whole time.

Extraction tries a small model first. It escalates once to the large model when the small model's result fails hard validation, misses the tool call, or fails any deterministic check (line sum, tax sum, payable, IBAN mod-97, currency).

Data minimization: the prompt contains only the file and a fixed instruction. There is no tenant data, no client list and no user data.

Workers never call a real API. All tests use the scripted or mock provider.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.
- Never squeeze code to fit a size limit.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0042_extraction.sql
backend/crates/kernel/src/error.rs
backend/crates/commands/src/command.rs
backend/crates/commands/src/batch.rs
backend/crates/ai/tests/claude_http.rs
backend/crates/api/src/lib.rs
backend/crates/api/src/error_response.rs
backend/crates/mcp/src/call.rs
backend/crates/config/src/ai.rs
backend/crates/config/tests/ai.rs
backend/crates/extraction/Cargo.toml
backend/crates/extraction/src/lib.rs
backend/crates/extraction/src/prompt.rs
backend/crates/extraction/src/parse.rs
backend/crates/extraction/src/run.rs
backend/crates/extraction/tests/parse.rs
backend/crates/extraction/tests/run.rs
backend/crates/extraction/tests/support/mod.rs
backend/crates/proposals/src/model.rs
backend/crates/proposals/src/apply.rs
backend/crates/inbox/src/record.rs
backend/crates/inbox/tests/record.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/routes/inbox.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/inbox_extract_http.rs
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

R1: Configuration (`config/src/ai.rs`).

| Variable | Default |
|---|---|
| `APP_AI_EXTRACT_MODEL_SMALL` | `claude-haiku-5-5` |
| `APP_AI_EXTRACT_MODEL_LARGE` | `claude-opus-5-5` |

Both are validated like `APP_AI_MODEL`: non-empty, at most 100 characters.

R2: Proposal origin. Migration `0042_extraction.sql` adds `extraction` to the allowed proposal origins, and `Origin::Extraction` is added.

When a proposal with origin `extraction` is applied, its `inbox.record_fields` step records `fields_source = 'ai'`. Any other origin, or a direct call, keeps `manual`. The command learns the origin from the apply context, never from the step input; a client can never choose `ai` itself. Structurally: `CommandCtx` gains `origin() -> Option<&str>`, set through a new `Batch::with_origin`. `apply_as` sets it from the stored proposal row, and `RecordInboxFields` reads it. Without it, the origin is `None`.

R3: The request (`prompt.rs`). One `MessagesRequest`:
- `system`: a fixed instruction to read the purchase invoice or receipt and call the tool `record_fields` exactly once. It says: amounts are integer cents, dates are ISO, and values are never invented; leave optional fields empty when they are absent.
- one user message:
  - a PDF is a `document` block (`base64`, `application/pdf`);
  - a PNG or JPEG is an `image` block (`base64`, with its media type);
  - followed by a short text block.
- `tools`: only `record_fields`, whose input schema matches `DocumentFields`.
- No tenant, client, user or organization data appears anywhere in the request.

R4: Parsing and validation (`parse.rs`). Take the first `tool_use` block named `record_fields` and deserialize it into `DocumentFields`. Then run 027b's hard validation, followed by the soft checks.

| Result | Meaning |
|---|---|
| `Valid { fields, failures }` | hard validation passed; `failures` holds any soft-check failures |
| `Invalid(reason)` | no tool call, bad JSON, or hard validation failed |

R5: The run (`run.rs`), `extract(db, provider, settings, tenant, caller: (Actor, MembershipRole), inbox_id)`.

**Preconditions:**
- The row must exist in the tenant (404 otherwise).
- It must be `pending_extraction` with a file. Otherwise 409 `inbox_fields_not_pending`.
- No open proposal may already contain an `inbox.record_fields` step for this `inbox_id`. Otherwise 409 `inbox_extraction_open`.
- The provider must be in mode `live`. Demo gives 409 `ai_extraction_unavailable`.

**Models:**
- Call the small model first.
- If it gives `Invalid`, or `Valid` with any failures, call the large model once.
- Use the large model's `Valid` result, even when it has failures; a person sees them.
- If both give `Invalid`, create no proposal and answer 422 `inbox_extraction_failed`, naming the reasons in the message. For this, the kernel gets `AppError::Unprocessable { code, message }` (422 with its own code), with its arms in `error_response.rs` and `mcp/src/call.rs`.

**Records:**
- Every call records usage, as chat does.
- The proposal is created with:
  - origin `extraction`;
  - `model` = the model whose result is used;
  - `usage_id` = that call's usage;
  - summary "Fields for {number} from {supplier_name}";
  - a rationale that names the failed checks, or "All checks passed";
  - one step, `inbox.record_fields { inbox_id, fields }`.
- The proposal is never applied automatically: `inbox.record_fields` already has `auto_allowed: false`.
- Audit `inbox.extract`, recording the models used and the outcome, never the file or the fields.

R6: API.
- `POST /api/v1/inbox/{id}/extract`, with `DocumentsWrite`, CSRF and `Idempotency-Key`.
- It answers 201 with the proposal view.
- It is in the contract, and the api-client is regenerated.
- The AI request timeout applies: the route lives in `routes::inbox::extract_router()`, which `api/src/lib.rs` merges into the chat route group.

R1 also needs `ai/tests/claude_http.rs`: its full `AiSettings` literal gets `..AiSettings::default()`.

R7: i18n. NL and EN for:
- `error.inbox_extraction_open`, `error.ai_extraction_unavailable`, `error.inbox_extraction_failed`;
- `proposal.origin.extraction`.

R8: Tests.

| File | Covers |
|---|---|
| `extraction/tests/parse.rs` | valid input; a missing tool call; bad JSON; a hard failure; soft failures kept |
| `extraction/tests/run.rs`, with a scripted provider | small valid and clean gives one call with the small model; small invalid gives a large call and a proposal with the large model; small with a soft failure escalates; both invalid gives 422 and no proposal; demo gives 409; not pending gives 409; an open proposal gives 409; PDF, PNG and JPEG block shapes; the request JSON never contains the organization's name, email or KvK; usage is recorded per call |
| `inbox/tests/record.rs` | a batch with origin `extraction` gives `fields_source = 'ai'`; no origin, or another origin, stays `manual`. The real apply path is covered in `extraction/tests/run.rs` and the HTTP test. |
| `api/tests/inbox_extract_http.rs` | upload a PDF, extract with the mock provider, and a proposal appears; approve it and the document is `received` with `ai`; reject it and the document stays pending, and a new extract is allowed; read-only gets 403 |

## Edge cases

E1: The model returns amounts as decimals or strings. That is `Invalid`, which escalates, and is never coerced silently.

E2: A rejected proposal frees the document for a new extraction, or for manual entry.

E3: Approving a stale proposal after someone entered the fields by hand gives `inbox_fields_not_pending` from 027b; the proposal shows as failed.

## Deviations
None.
