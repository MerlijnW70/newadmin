# 007b: The pnpm Workspace and a Generated, Typed TypeScript `api-client`

## Overview
Job 007 is merged, and `contract/openapi.json` (OpenAPI 3.1) is now the checked-in contract of the backend. The Rust tests fail when the code and the contract drift apart.

This job starts the frontend side of the monorepo, following ARCHITECTURE §7 and §9:
- a pnpm workspace;
- its first package, `packages/api-client`, with TypeScript types **generated** from the contract;
- a small hand-written client on top of those types.

A second drift check fails when the contract changes and the generated types were not regenerated. Together, the two checks make an end-to-end chain from Rust types to the contract to the TypeScript types.

Later packages (`tokens`, `logic`, `design-web`, `apps/web`) and the mobile app call the backend only through this client.

Ground rules, as before:
- Add only what is listed.
- No source file over 500 lines.
- No code comments.
- No product name outside `app.toml`. The package scope is the neutral `@app`.

```lightjob-scope
package.json
pnpm-workspace.yaml
pnpm-lock.yaml
tsconfig.base.json
tools/check-file-size.mjs
packages/api-client/package.json
packages/api-client/tsconfig.json
packages/api-client/scripts/generate.mjs
packages/api-client/src/generated/schema.d.ts
packages/api-client/src/client.ts
packages/api-client/src/errors.ts
packages/api-client/src/csrf.ts
packages/api-client/src/index.ts
packages/api-client/test/client.test.ts
packages/api-client/test/errors.test.ts
packages/api-client/test/csrf.test.ts
packages/api-client/test/types.test-d.ts
packages/api-client/test/generated.test.ts
```

```lightjob-gate
docker compose -f infra/docker-compose.yml up -d --wait
cargo fmt --manifest-path backend/Cargo.toml --all -- --check
cargo clippy --manifest-path backend/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml --workspace --locked
pnpm install --frozen-lockfile
pnpm -r run typecheck
pnpm -r run test
node tools/check-file-size.mjs
```

## Requirements

R1: Workspace.
- **Root `package.json`.**
  - `private: true`, `name: "workspace"`.
  - `packageManager` pinned to the installed pnpm, `pnpm@8.15.6`.
  - `engines.node` set to `>=24`.
  - No runtime dependencies.
- **`pnpm-workspace.yaml`** lists `packages/*` and `apps/*`.
- **`tsconfig.base.json`** sets `strict`, `noUncheckedIndexedAccess`, `exactOptionalPropertyTypes`, `module`/`moduleResolution` `NodeNext` or `Bundler` (the worker picks one and explains why), `target ES2022`, and `skipLibCheck: false` for our own sources.
- **Versions.** All dependency versions are pinned exactly, with no `^` or `~`, so installs are reproducible. Use current stable releases.

R2: Package `@app/api-client`.
- **Manifest.** `type: module`, `private: true`, and `exports` pointing at `src/index.ts`. Consumers are bundlers and TS, so there is no build step yet.
- **Dependencies.**
  - Runtime: only `openapi-fetch`.
  - Dev: `openapi-typescript`, `typescript`, `vitest` and `@types/node`, which the tests and the script need for `node:fs`.
  - Dev, for type checking only: `@types/js-yaml` and `json-schema-to-ts`. openapi-typescript's dependency `@redocly/openapi-core` publishes types that reference these two packages without declaring them, so they are needed to type-check with `skipLibCheck: false`.
  - **TypeScript version.** TypeScript is pinned to the newest 5.x release. openapi-typescript builds its output with the TS 5 compiler API, which TypeScript 7 (the native port) does not ship.
- **Scripts:**
  - `generate` runs `node scripts/generate.mjs`.
  - `typecheck` runs `tsc --noEmit -p .`.
  - `test` runs `vitest run --typecheck`.

R3: Generation (`scripts/generate.mjs`).
- **Input and output.** It reads `../../contract/openapi.json` and uses the `openapi-typescript` **Node API**, not shell redirection, to write `src/generated/schema.d.ts`.
- **Output format.** The output is LF-only, ends in a newline and has a fixed header line `// generated from contract/openapi.json by scripts/generate.mjs; do not edit`. That header is the only comment allowed, because the file is generated.
- **Function.** The script exports `async function render(): Promise<string>`, which returns the exact file text without writing it. The drift test reuses it.
- **Command-line use.** When run directly, it writes the file.

R4: Drift check (`test/generated.test.ts`). The test asserts that `render()` equals the checked-in `src/generated/schema.d.ts` byte for byte. On failure the message says: `run pnpm --filter @app/api-client generate`.

R5: Client (`src/client.ts`).
- **Function.** `createApiClient(options)` returns a typed `openapi-fetch` client over the generated `paths`.
- **Options:**
  - `baseUrl: string`
  - optional `fetch` (for tests and native)
  - optional `getCsrfToken: () => string | undefined`, which defaults to the browser cookie reader from R6
- **Behaviour.**
  - Every request uses `credentials: "include"`.
  - Requests with a method other than GET, HEAD or OPTIONS get the `x-csrf-token` header when `getCsrfToken()` returns a value. GET requests never carry it.
  - The CSRF header name is exported as a constant equal to the contract's `csrf_header` scheme name. A test checks this against the contract.

R6: CSRF cookie reader (`src/csrf.ts`).
- **Function.** `readCsrfCookie(cookieHeader: string): string | undefined` parses a `document.cookie`-style string.
- **Precedence.** It prefers `__Host-csrf` over `csrf`.
- **Edge cases.** It ignores malformed pairs, and if a name appears more than once, the first occurrence wins.
- **Default.** The default `getCsrfToken` reads `globalThis.document?.cookie`. Without a `document`, as in native or Node, it returns `undefined`.

R7: Errors (`src/errors.ts`).
- **Class.** `class ApiError extends Error` has the fields `status`, `code`, `requestId` and `fields`. `fields` is an array of `{ field, code, message }` from the contract's `FieldErrorBody`.
- **Constructor.** `ApiError.from(status, body)` builds one from the contract's `ErrorResponse`.
- **Fallback.** For a body that is not a valid `ErrorResponse`, it still returns an `ApiError` with code `unknown_error` and never throws.
- **Unwrap helper.** `unwrap(result)` takes an `openapi-fetch` result. It returns `data`, or throws `ApiError`. For a 204 it returns `undefined`.
- **Types.** All of these types come from the generated schema, not from hand-written copies.

R8: Public surface (`src/index.ts`). It exports `createApiClient`, `ApiError`, `unwrap`, `readCsrfCookie`, `CSRF_HEADER`, and the generated types `paths` and `components`.

R9: File-size gate (`tools/check-file-size.mjs`).
- **Coverage.** Extend the check to `.ts`, `.tsx`, `.mjs` and `.js` files under `packages/` and `apps/`, next to `backend/**/*.rs`, with the same 500-line limit.
- **Skipped folders.** It skips `node_modules`, `target`, `dist` and any folder named `generated`. Generated code is checked by its drift tests, not by the line limit.
- **Output.** The summary line reports Rust and TS counts separately.

R10: Tests (vitest, no network). Use a fake `fetch`.
- **`client.test.ts`** covers E1 to E4.
- **`csrf.test.ts`** covers E5.
- **`errors.test.ts`** covers E6.
- **`types.test-d.ts`** covers E7, using `expectTypeOf`.
- **`generated.test.ts`** covers E8.

## Edge cases

E1: `GET /api/v1/members` sends `credentials: "include"` and no `x-csrf-token` header, even when a token is available.
E2: `PATCH /api/v1/organization` with `getCsrfToken` returning `t1` sends the header `x-csrf-token: t1` and a JSON body `{ "name": … }`. With `getCsrfToken` returning `undefined`, the header is absent.
E3: `CSRF_HEADER` equals the `name` of `components.securitySchemes.csrf_header` in `contract/openapi.json`, which the test reads from disk.
E4: A 422 response with a contract `ErrorResponse` body containing two field errors makes `unwrap` throw an `ApiError` with status 422, code `validation_failed`, the request id, and both fields. A 204 from logout makes `unwrap` return `undefined`.
E5: Given `"a=1; __Host-csrf=X; csrf=Y"`, the reader returns `X`. Given `"csrf=Y; csrf=Z"`, it returns `Y`. Given `"garbage; =; csrf"`, it returns `undefined`. Given `""`, it returns `undefined`.
E6: `ApiError.from(500, "not json")` and `ApiError.from(502, { foo: 1 })` both give code `unknown_error`, keep the status and do not throw.
E7: Type-level checks:
- The `GET /api/v1/members` data type has `members[number].role` equal to the union `"owner" | "admin" | "member" | "bookkeeper" | "readonly"`.
- The `register` body requires `email`, `password`, `display_name` and `organization_name`.
- An unknown path is a type error, shown with `// @ts-expect-error`. That directive is allowed in this test file, because it is an assertion and not a comment.

E8: Changing `contract/openapi.json` without running `generate` fails `pnpm -r run test` with the regenerate hint. The worker describes one observed failing run in the delivery notes and does not commit it.

## Deviations
None.
