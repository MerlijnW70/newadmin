# 047: Every error answer follows one contract, and limits live in one place

## Overview
A frontend and contract audit found four gaps between the backend and its contract:

- **M1:** Axum's built-in extractor rejections (malformed JSON 400, a missing or mistyped field 422, an invalid UUID in a path 400, a bad query string 400) pass through as `text/plain`. Every operation documents `ErrorResponse` as its error body, so the client turns these into `unknown_error` and the form shows "service unavailable". `render_errors` (`api/src/error_response.rs`) only rewrites 404, 405, 408, 413 and 415.
- **M8:** password and name limits are written down three times: in Rust (`auth/src/password.rs`, 12..=128), in `logic/src/register.ts` (12, 128, 120) and as literal numbers in the en and nl texts. The contract has no `minLength` / `maxLength`.
- **L7:** `ErrorDetail.code` is a plain `string` in the contract and in `ApiError`. The frontend learns the codes only from a test that scans the Rust sources.
- **L8:** the test `document_covers_exactly_the_forty_nine_operations` in `api/tests/contract.rs` checks 137 operations.

Structural fix:
- Every request that a handler never sees because extraction failed gets the standard `ErrorResponse` with a code, through the existing error rendering.
- Field limits are declared once in Rust, published in the contract, read by the frontend from the generated contract, and interpolated into texts.
- The set of error codes is generated from the same scan that the i18n gate uses, into a typed list in the API client, with a freshness test.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name: never write the name of any other product in code, tests, commits or notes.
- Every new user-facing code is a `kernel::Code`, declared once, with `error.<code>` texts in both en and nl.

```lightjob-scope
backend/crates/api/src/idempotency/mod.rs
backend/crates/api/src/routes/mcp.rs
backend/crates/api/src/routes/oauth.rs
backend/Cargo.toml
backend/Cargo.lock
backend/crates/api/Cargo.toml
backend/crates/auth/Cargo.toml
packages/api-client/src/generated/limits.ts
packages/api-client/test/generated.test.ts
packages/api-client/src/index.ts
tools/rust-codes.ts
packages/logic/test/login.test.tsx
packages/logic/test/password_reset.test.tsx
packages/logic/test/session.test.tsx
packages/design-web/src/auth/RegisterForm.tsx
packages/design-web/src/auth/ResetConfirmForm.tsx
packages/design-web/src/auth/PasswordChangeForm.tsx
packages/design-web/src/auth/LoginForm.tsx
packages/design-web/test/account-mail.test.tsx
packages/design-web/test/password-change.test.tsx
packages/design-web/test/register.test.tsx
packages/logic/src/index.ts
apps/web/test/app.test.tsx
packages/logic/test/consent.test.tsx
packages/i18n/test/i18n.test.ts
backend/crates/kernel/src/codes.rs
backend/crates/api/src/error_response.rs
backend/crates/api/src/extract.rs
backend/crates/api/src/lib.rs
backend/crates/api/tests/rejections_http.rs
backend/crates/api/tests/contract.rs
backend/crates/auth/src/password.rs
backend/crates/auth/src/signup.rs
backend/crates/auth/src/limits.rs
backend/crates/auth/src/lib.rs
backend/crates/api/src/routes/auth.rs
backend/crates/api/src/routes/account.rs
backend/crates/api/src/openapi.rs
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
packages/api-client/src/generated/error-codes.ts
packages/api-client/src/errors.ts
packages/api-client/src/index.ts
packages/api-client/scripts/generate.mjs
packages/api-client/scripts/error-codes.mjs
packages/api-client/test/error-codes.test.ts
packages/api-client/package.json
packages/i18n/src/index.ts
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
packages/i18n/test/error-codes.test.ts
packages/i18n/test/interpolation.test.ts
packages/i18n/test/support/rust-codes.ts
packages/logic/src/register.ts
packages/logic/src/password_reset.ts
packages/logic/src/limits.ts
packages/logic/test/register.test.tsx
packages/logic/test/password_reset.test.tsx
backend/crates/api/src/routes/account_mail.rs
backend/crates/api/src/routes/agents.rs
backend/crates/api/src/routes/ai.rs
backend/crates/api/src/routes/ai_chat.rs
backend/crates/api/src/routes/ai_quote.rs
backend/crates/api/src/routes/audit.rs
backend/crates/api/src/routes/autonomy.rs
backend/crates/api/src/routes/bank.rs
backend/crates/api/src/routes/clients.rs
backend/crates/api/src/routes/documents.rs
backend/crates/api/src/routes/einvoice.rs
backend/crates/api/src/routes/health.rs
backend/crates/api/src/routes/imports.rs
backend/crates/api/src/routes/inbox.rs
backend/crates/api/src/routes/inbox_upload.rs
backend/crates/api/src/routes/issuing.rs
backend/crates/api/src/routes/mail.rs
backend/crates/api/src/routes/members.rs
backend/crates/api/src/routes/meta.rs
backend/crates/api/src/routes/mfa.rs
backend/crates/api/src/routes/numbering.rs
backend/crates/api/src/routes/oauth.rs
backend/crates/api/src/routes/oauth_consent.rs
backend/crates/api/src/routes/organization.rs
backend/crates/api/src/routes/outbox.rs
backend/crates/api/src/routes/passkeys.rs
backend/crates/api/src/routes/payments.rs
backend/crates/api/src/routes/pdf.rs
backend/crates/api/src/routes/peppol.rs
backend/crates/api/src/routes/proposals.rs
backend/crates/api/src/routes/reminders.rs
backend/crates/api/src/routes/rompslomp.rs
backend/crates/api/src/routes/rompslomp_xlsx.rs
backend/crates/api/src/routes/security.rs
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

R1: Extractor rejections render as `ErrorResponse` (`api/src/extract.rs`, `error_response.rs`).
- Add `ApiJson<T>`, `ApiPath<T>` and `ApiQuery<T>` extractors that wrap Axum's and turn a rejection into an `AppError`:
  - malformed or non-JSON body: `BadRequest { code: "invalid_body" }`;
  - a body that parses as JSON but does not match the type (missing field, wrong type, unknown enum value): `Validation` with one field error whose `field` is the JSON path serde reports (or `body` when there is none) and code `invalid_value`;
  - a path or query value that does not parse: `BadRequest { code: "invalid_parameter" }`.
- Replace `axum::Json`, `axum::extract::Path` and `axum::extract::Query` **as extractors** in every route with these. Responses keep using `axum::Json`.
- As a backstop, `render_errors` also renders any remaining 400 or 422 response without the `Rendered` marker as `BadRequest { code: "invalid_body" }`, so no plain-text error can leave the API.
- The contract does not change for this, because every operation already documents `ErrorResponse`.

R2: Limits declared once (`auth/src/limits.rs`).
- Constants for the password length (12..=128), display name length and organization name length, used by every validator that checks them today.
- The request schemas that carry these fields (`RegisterBody`, reset confirm, password change, and any other with the same fields) declare `minLength` and `maxLength` through utoipa attributes from these constants. Regenerate the contract and client types.

R3: The frontend reads limits from the contract (`logic/src/limits.ts`).
- One module exports the limits, read from the generated schema types or a small generated constant derived from `contract/openapi.json` by the existing generate script. `register.ts`, `password_reset.ts` and the password change logic use it. No numeric literal for these limits remains in `packages/logic` or in the texts.
- `t(locale, key, values?)` gets interpolation of `{name}` placeholders. A test checks that, for every key, en and nl use the same set of placeholders. The texts that mention the limits use `{min}` and `{max}`.

R4: Typed error codes (`api-client`).
- A script (`scripts/error-codes.mjs`, run by the package's `generate` script) writes `src/generated/error-codes.ts`: a sorted `ERROR_CODES` array and the `ErrorCode` union type, from the same Rust scan the i18n gate uses. Move the scanner where both can import it without the i18n tests depending on the api-client, or the other way round; keep a single implementation.
- `ApiError.code` is typed `ErrorCode | "unknown_error"`.
- `api-client/test/error-codes.test.ts` fails when the generated file differs from a fresh scan, so a new Rust code without regeneration breaks the gate.
- The i18n error-code test keeps its current guarantees.

R5: Contract test name (`api/tests/contract.rs`).
- Rename the test so its name does not contain a count, and keep its assertion.

R6: Texts (en / nl).
- `invalid_body`: `The request could not be read. Reload the page and try again.` / `Het verzoek kon niet worden gelezen. Laad de pagina opnieuw en probeer het nog eens.`
- `invalid_value`: `This value is not valid.` / `Deze waarde is niet geldig.`
- `invalid_parameter`: `The address contains an invalid value.` / `Het adres bevat een ongeldige waarde.`
- Change existing limit texts to use `{min}` and `{max}`, keeping their wording.

R7: Tests.
- `api/tests/rejections_http.rs` (new): E1 to E4.
- `i18n/test/interpolation.test.ts` (new): E5.
- `api-client/test/error-codes.test.ts` (new): R4.
- Register and reset logic tests use the shared limits.

R9 (v2): Decisions.
- Responses that render their own JSON error on purpose are marked as rendered with an exported `mark_rendered` from `api/src/error_response.rs`: the idempotency refusals, the MCP JSON-RPC answers and the OAuth errors. The backstop rewrites only unmarked 400/422 responses.
- Id paths keep their existing `invalid_id` contract through `members::path_id`; `invalid_parameter` covers query values and typed paths. E3 asserts `invalid_id` for a malformed document id.
- `ApiJson` deserializes through `serde_path_to_error` (a workspace dependency, already in the lock file through axum) to name the field path; it does not parse axum's message text.
- A missing or non-JSON content type keeps 415 `unsupported_media_type`; `invalid_body` is for unreadable or malformed bodies.
- The organization name limit is declared once in `org` and re-exported by `auth::limits` (`auth` depends on `org`).
- Schemas take the limits through `schema_with` functions built from the constants.
- `generate.mjs` also writes `packages/api-client/src/generated/limits.ts` from the contract; `index.ts` exports it, and `generated.test.ts` checks it is fresh.
- The Rust code scanner moves unchanged to `tools/rust-codes.ts`; the i18n test support re-exports it and the api-client script imports it.
- `ApiError.code` is typed as `ErrorCode` or one of the client-side codes the client itself produces (such as `client_closed`, `unknown_error`); the constructor narrows any other string to `unknown_error` at run time. Tests that build `ApiError` with arbitrary strings use real codes.
- Forms pass the limits when rendering hint and error texts with `{min}`/`{max}`; `errorMessage` takes optional values. Tests expect the interpolated texts, and `i18n.test.ts` asserts the placeholders.

## Edge cases

E1: Malformed JSON. `POST` login with body `{"email":` gets 400 `ErrorResponse` with code `invalid_body` and `content-type: application/json`.

E2: Wrong shape. `POST` register with `"email": 5` gets 422 with a field error for `email`, code `invalid_value`.

E3: Bad path. `GET /api/v1/documents/not-a-uuid` (as a signed-in member) gets 400 `invalid_parameter`.

E4: Backstop. A test route that returns a bare `(StatusCode::BAD_REQUEST, "x")` is rendered as `ErrorResponse` with `invalid_body`.

E5: Interpolation. `t("nl", key, { min: 12, max: 128 })` fills both placeholders. A missing value leaves the placeholder visible, never `undefined`. en and nl placeholder sets are equal for every key.

## Deviations
None.
