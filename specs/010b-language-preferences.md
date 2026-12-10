# 010b: Language Preferences: User UI Language, Organization Default, Client Document Language

## Overview
NewAdmin speaks Dutch and English (008f). The owner has English-speaking clients, so the backend must know three things:
- **The user's own UI language.** Each person chooses the language they work in.
- **The organization's default language.** New clients start with it.
- **Each client's document language.** Quotes and invoices to that client will be written in it (used from 012 on), independently of who is working.

The supported languages are defined **once in Rust** as `kernel::Locale` and published in the OpenAPI contract as the `Locale` enum. The frontend's registry (008f) must match it exactly, and a test enforces that, so the two lists can never drift apart.

Changing your own language is a personal setting that every role may change. It still runs through a command, so it is permission-checked and audited, under a new `AccountSelf` permission that every role has.

Ground rules, as before:
- Add only what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments, except generated headers and the `@ts-expect-error` markers that type tests need.
- No product name.

```lightjob-scope
backend/Cargo.lock
backend/migrations/0007_locales.sql
backend/crates/kernel/src/lib.rs
backend/crates/kernel/src/locale.rs
backend/crates/kernel/src/permissions.rs
backend/crates/auth/src/account.rs
backend/crates/org/Cargo.toml
backend/crates/org/src/lib.rs
backend/crates/org/src/locale.rs
backend/crates/org/tests/locale.rs
backend/crates/clients/src/model.rs
backend/crates/clients/src/validate.rs
backend/crates/clients/src/commands.rs
backend/crates/clients/src/query.rs
backend/crates/clients/tests/clients.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/account.rs
backend/crates/api/src/routes/organization.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/contract.rs
backend/crates/api/tests/auth_http.rs
backend/crates/api/tests/clients_http.rs
backend/crates/api/tests/locale_http.rs
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
packages/api-client/test/client.test.ts
packages/api-client/test/types.test-d.ts
packages/logic/test/helpers.tsx
apps/web/test/app.test.tsx
packages/i18n/test/contract-locales.test.ts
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

R1: `kernel::Locale` (`kernel/src/locale.rs`).
- `enum Locale { Nl, En }` derives `Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema`.
  - It serializes as the lowercase codes `"nl"` and `"en"`.
  - In the contract it is a named `Locale` component, a string enum.
- Methods and constants:
  - `Locale::ALL: [Locale; 2]`, in the order `Nl`, `En`.
  - `Locale::DEFAULT` is `Nl`.
  - `as_str()` returns the code.
  - `FromStr` accepts only the exact lowercase codes. Anything else returns `AppError::Validation` with a single field error whose code is `invalid_locale`. The field name is supplied by the caller, so the function signature is `Locale::parse_field(value, field)`.
- Re-export it from `kernel`.

R2: Migration `0007_locales.sql`.
- `users.locale`: `text NOT NULL DEFAULT 'nl' CHECK (locale IN ('nl','en'))`.
- `organizations.default_locale`: same definition.
- `clients.document_locale`: same definition.
- Existing rows receive the default. No new grants are needed, because the existing grants and policies cover these columns.

R3: Permission `AccountSelf`.
- Add `Permission::AccountSelf`, with `as_str` returning `"account_self"`.
- `role_allows` gives it to **every** role.
- The existing permission-matrix unit test is extended to 9 permissions.

R4: Commands (`org/src/locale.rs`, re-exported from `org`). All run through `execute`.

| Command | Permission | Input | Effect | Output |
|---|---|---|---|---|
| `account.set_locale` | `AccountSelf` | `SetUserLocale { locale: String }` | `UPDATE users SET locale = $1 WHERE id = <actor user>` | `UserLocale { locale: Locale }` |
| `org.set_default_locale` | `OrgManage` | `SetDefaultLocale { locale: String }` | `UPDATE organizations SET default_locale = $1 WHERE id = <tenant>` | `OrganizationLocale { default_locale: Locale }` |

- **User id.** `account.set_locale` takes the user id from the command context's actor, never from the input. If the actor is not a human user, it returns `permission_denied`.
- **Parsing.** Both commands parse the locale with `Locale::parse_field(locale, "locale")`.
- **Audit.** The audit input records the parsed locale.
- **Dependencies.** `org/Cargo.toml` gains the same dev-dependencies that `clients` uses for `TestDb` tests.

R5: Account and session.
- `AccountUser` gains `locale: Locale`.
- `AccountOrganization` gains `default_locale: Locale`.
- `load_account` selects both columns.

The session and login responses therefore carry the user's language and each organization's default language. The frontend uses them in a later UI job.

R6: Clients.
- `Client` gains `document_locale: Locale`.
- `ClientInput` gains `document_locale: Option<String>`.
- **Create.**
  - `None` takes the organization's `default_locale`, read in the same transaction.
  - An invalid value returns the field error `document_locale` / `invalid_locale`. It is collected together with the other field errors into one validation error.
- **Update.** It is a full replace, as for the other fields: `None` resets the value to the organization default.
- **Archive and restore** do not touch the document language.
- **Read.** `get_client` and `list_clients` return the field.

R7: HTTP.

| Method | Path | Gate | Body | Success |
|---|---|---|---|---|
| PUT | `/api/v1/account/locale` | `account.set_locale` | `{ locale }` | 200 `UserLocale` |
| PUT | `/api/v1/organization/default-locale` | `org.set_default_locale` | `{ locale }` | 200 `OrganizationLocale` |

- Both are protected by CSRF, run through `execute` with the session's `Human` actor in the active organization, and declare `session_cookie` and `csrf_header`.
- The new account route lives in a new `routes/account.rs`.
- Contract:
  - `contract/openapi.json` and `schema.d.ts` are regenerated.
  - `contract.rs` lists 25 operations.
  - The `Locale` schema is present with the enum `["nl","en"]`.

R8: Cross-check (`packages/i18n/test/contract-locales.test.ts`).
- The test reads `contract/openapi.json` with `node:fs`, resolving the path relative to the test file.
- It asserts that `components.schemas.Locale.enum`, as a set, equals `LOCALES` from `@app/i18n`.
- Adding a language on one side only then fails the gate.

R9: Fixtures. The TypeScript test fixtures typed from the contract are updated with the new required fields: `locale` on `user`, and `default_locale` on organizations. Values are `"nl"`, unless a test needs `"en"`. They are not loosened with casts or optional types.

## Edge cases

E1: `Locale` parsing.
- `"nl"` and `"en"` parse.
- `"NL"`, `"en-GB"`, `"de"`, `""` and `" nl"` each return `invalid_locale` for the given field.
- Serde round-trips `"en"`.

E2: A new user, a new organization and a new client all default to `nl`.

E3: `account.set_locale`.
- Setting `"en"` updates only the acting user. Another member of the same organization keeps `nl`.
- A `readonly` user may set their own locale, because `AccountSelf` is granted to every role.
- An audit row `account.set_locale` is written.

E4: `org.set_default_locale`.
- A `member` gets `permission_denied`; an `admin` succeeds.
- Changing the default **does not change** the document language of existing clients. A client created afterwards without a `document_locale` gets the new default.

E5: Clients.
- Create with `document_locale: "en"` stores `en`.
- Create with `"fr"` returns 422 with `document_locale` / `invalid_locale`, together with any other field errors.
- Update without `document_locale` resets to the organization default.
- Archive keeps the document language.

E6: Over HTTP:
- `PUT /api/v1/account/locale {"locale":"en"}` returns 200, and a following `GET /api/v1/auth/session` shows `account.user.locale == "en"`.
- `{"locale":"xx"}` returns 422 `invalid_locale`.
- Without `x-csrf-token` the request returns 403 `csrf_failed`.
- `PUT /api/v1/organization/default-locale` by a `member` returns 403 `permission_denied`.

E7: The R8 cross-check passes. Adding `"de"` to the contract enum alone, or to the registry alone, would fail it. No test needs to show that failure; the set comparison guarantees it.

## Deviations
None.
