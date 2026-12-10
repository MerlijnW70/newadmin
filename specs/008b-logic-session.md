# 008b: The Headless `logic` Package for Session, Auth Hooks and the Login and Register Screen Contracts

## Overview
Jobs 007b and 008a are merged. `@app/api-client` provides a typed client, `ApiError` and `unwrap`. `@app/tokens` provides the design tokens.

ARCHITECTURE §7 separates **logic from design**. The `logic` package holds all screen behaviour as React hooks, with no JSX, no styling and no DOM or platform APIs. This lets the web design and, later, the React Native design both use it unchanged.

For each screen, `logic` exports a **view contract**: a TypeScript interface with values, errors, flags and callbacks. A design package renders that contract and nothing more, so a new design is a new package that renders the same contracts.

Error and validation messages are **codes**, not text. Turning a code into words belongs to the design and i18n layer, which keeps `logic` free of language.

This job creates `packages/logic` with:
- an API provider;
- session hooks: query and mutations;
- the contracts and hooks for the login form and the register form.

Ground rules, as before:
- Add only what is listed.
- No file over 500 lines.
- No comments, except the allowed `@ts-expect-error` assertions in tests.
- No product name outside `app.toml`.
- Pin every version exactly.
- Generators, if any, are TypeScript.

```lightjob-scope
pnpm-lock.yaml
packages/logic/package.json
packages/logic/tsconfig.json
packages/logic/vitest.config.ts
packages/logic/src/index.ts
packages/logic/src/provider.tsx
packages/logic/src/session.ts
packages/logic/src/form.ts
packages/logic/src/login.ts
packages/logic/src/register.ts
packages/logic/test/helpers.tsx
packages/logic/test/session.test.tsx
packages/logic/test/login.test.tsx
packages/logic/test/register.test.tsx
packages/logic/test/contracts.test-d.ts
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

R1: Package `@app/logic`.
- **Manifest.** `type: module`, `private: true`, `exports` pointing to `src/index.ts`.
- **Dependencies.**
  - `@app/api-client`, through `workspace:*`.
  - `@tanstack/react-query`, pinned exactly.
  - Peer dependency: `react`.
- **Dev dependencies.** These are pinned exactly:
  - `react` and `@types/react`;
  - `@testing-library/react`;
  - one DOM environment for tests only, either `happy-dom` or `jsdom`; the worker picks one and gives the reason;
  - the peers that `@testing-library/react` requires: `react-dom`, `@types/react-dom` and `@testing-library/dom`;
  - the same `typescript`, `vitest` and `@types/node` versions as the other packages.
- **No DOM in source.** `src` must not use the DOM: no `document` and no `window`. Only the test environment has one.
- **Scripts.** `typecheck` runs `tsc --noEmit -p .`. `test` runs `vitest run --typecheck`.

R2: Provider (`provider.tsx`).
- **`ApiProvider`.** It takes `{ client, queryClient?, children }`. It provides the client through a React context and wraps `QueryClientProvider`. If no `queryClient` is given, it creates one with these defaults:
  - query `retry: false` when the error is an `ApiError` with a status below 500;
  - otherwise up to 2 retries;
  - `refetchOnWindowFocus: true`.
- **`useApiClient()`.** It returns the client. Outside the provider it throws an `Error` with the message `useApiClient must be used inside ApiProvider`.

R3: Session (`session.ts`).
- **Query key.** `SESSION_KEY = ["session"] as const`.
- **`useSession()`.** It returns a `SessionState`, which is one of:
  - `{ status: "loading" }`
  - `{ status: "anonymous" }`
  - `{ status: "authenticated", account, activeOrganizationId }`
  - `{ status: "error", error: ApiError }`
  - It calls `GET /api/v1/auth/session`.
  - A 401 response maps to `anonymous`. It is not an error state and is not retried.
  - Any other failure maps to `error`.
- **Mutations.** `useLogout()` and `useSwitchOrganization()` are mutations. On success they invalidate or set the session query:
  - Logout sets the session data to `anonymous` and clears all other cached queries.
  - Switch sets the session from the response.
- **Types.** All types come from `@app/api-client`'s generated `components`. No hand-written copies of the account shape.

R4: Form helper (`form.ts`).
- **`FieldErrors<K>`** is `Partial<Record<K, ErrorCode[]>>`, where `ErrorCode` is a string.
- **`fieldErrorsFrom(error, fields)`.** It maps an `ApiError`'s `fields` onto the known field names. Unknown field names go into a `form` bucket.
- **`formErrorFrom(error)`.** It maps the status to a form-level code:
  - 401 → `invalid_credentials`
  - 429 → `rate_limited`
  - 403 → the error's `code`, such as `signup_disabled`
  - 5xx, network failures and `unknown_error` → `unavailable`

R5: Login contract and hook (`login.ts`).

```ts
export interface LoginFormView {
  values: { email: string; password: string };
  fieldErrors: FieldErrors<"email" | "password">;
  formError: ErrorCode | undefined;
  submitting: boolean;
  canSubmit: boolean;
  setEmail(value: string): void;
  setPassword(value: string): void;
  submit(): void;
}
export function useLoginForm(options?: { onSuccess?: () => void }): LoginFormView;
```

- **Client-side checks.** These run on submit, before any network call. Their codes match the server's:
  - an empty email gives `required`;
  - an email without `@` gives `invalid_email`;
  - an empty password gives `required`.

  When any check fails, nothing is sent.
- **On submit.** The hook posts to `/api/v1/auth/login`.
  - On success it writes the session cache from the response, then calls `onSuccess`.
  - On failure it fills `fieldErrors` or `formError` through R4.
- **`canSubmit`** is false while submitting.
- **Editing a field** clears that field's errors and the `formError`.

R6: Register contract and hook (`register.ts`).
- **The contract.** `RegisterFormView` follows the same pattern for `email`, `password`, `displayName` and `organizationName`.
- **Client-side checks:**
  - `required` on every field;
  - `invalid_email`;
  - `password_length` when the password has fewer than 12 or more than 128 characters, counted by Unicode code points. This is the code the server returns (`backend/crates/auth/src/password.rs`);
  - `invalid_length` when the display name or the organization name has more than 120 characters after trimming, as the server checks (`backend/crates/auth/src/signup.rs`).
- **Same codes as the server.** For each field, every client-side code except `required` must be the code the server returns for the same field and condition. `required` is a client-only code for empty input.
- **On submit.** The hook posts to `/api/v1/auth/register` with the snake_case body. On success it writes the session cache and calls `onSuccess`. On failure it maps errors as in R5. The server's field names `display_name` and `organization_name` map back to `displayName` and `organizationName`.

R7: Public surface (`index.ts`). It exports:
- `ApiProvider` and `useApiClient`;
- `useSession`, `useLogout`, `useSwitchOrganization` and `SESSION_KEY`;
- `useLoginForm` and `useRegisterForm`;
- the types `LoginFormView`, `RegisterFormView`, `SessionState`, `FieldErrors` and `ErrorCode`;
- `fieldErrorsFrom` and `formErrorFrom`.

R8: Tests. Use a fake `fetch` passed to `createApiClient`, `renderHook` and `act`, with no network.
- `helpers.tsx` builds the wrapper with a fresh `QueryClient` per test.
- `session.test.tsx` covers E1 and E2.
- `login.test.tsx` covers E3 to E5.
- `register.test.tsx` covers E6 and E7.
- `contracts.test-d.ts` covers E8.

## Edge cases

E1: A session response of 200 gives `authenticated`, with `account.organizations[0].role` typed as the role union. A 401 gives `anonymous`, and the fake fetch shows that exactly one request was made, so there was no retry. A 500 gives `error`.
E2: After `useLogout().mutate()`, `useSession()` reports `anonymous` without refetching. A cached unrelated query is removed.
E3: Submitting with an empty email and an empty password sends no request. The field errors are `{ email: ["required"], password: ["required"] }`. Typing in the email field clears the email errors only.
E4: A 401 response gives `formError` `invalid_credentials`. A 429 gives `rate_limited`. A 503 or a fetch rejection gives `unavailable`. `submitting` returns to false in every case.
E5: A successful login calls `onSuccess` once, after which `useSession()` in the same tree is `authenticated` without an extra session request.
E6: A register attempt with an 11-character password gives `password: ["password_length"]` and sends no request. A server 422 with `fields: [{field: "organization_name", code: "invalid_length"}]` maps to `organizationName`. A 403 `signup_disabled` maps to `formError` `signup_disabled`. A display name of 121 characters gives `displayName: ["invalid_length"]`.
E7: The register request body uses snake_case keys exactly as the contract specifies.
E8: Type-level checks:
- `LoginFormView["fieldErrors"]` has no key other than `email` and `password`.
- `SessionState` narrowed to `authenticated` exposes `account.user.email: string`.
- Calling `setEmail(1)` is a type error.

## Deviations
None.
