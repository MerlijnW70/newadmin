# 007: The OpenAPI Contract, Generated from the Rust Types and Checked In

## Overview
This job builds on 006, which is merged. The backend serves these JSON endpoints:
- `/health`, `/ready` and `/api/v1/meta`
- `/api/v1/auth/*`
- `/api/v1/organization`
- `/api/v1/audit`
- `/api/v1/members*`
- `/api/v1/invitations/accept`

The web app, and later the mobile app, must never guess at this API. This job makes the Rust types the single source of truth:
- An **OpenAPI 3.1 document** is generated with `utoipa` from the real request and response types and the handler annotations.
- The document is **checked in** at `contract/openapi.json`.
- A **test fails whenever code and contract drift apart**.

The TypeScript client is generated from this file in the next job.

This job also removes a duplication that blocks a clean schema. Two crates each carry their own `serialize_with` helper for `MembershipRole`: `role_as_str` in auth and `role_name` in members. The role becomes a proper serde and schema type in `kernel` instead.

Ground rules, as before:
- Add only what is listed.
- No Rust file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No code comments.
- No product name outside `app.toml`. The contract title is neutral, so renaming the app does not change the contract.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/crates/kernel/Cargo.toml
backend/crates/kernel/src/ids.rs
backend/crates/kernel/src/error.rs
backend/crates/auth/Cargo.toml
backend/crates/auth/src/account.rs
backend/crates/org/Cargo.toml
backend/crates/org/src/rename.rs
backend/crates/commands/Cargo.toml
backend/crates/commands/src/audit.rs
backend/crates/members/Cargo.toml
backend/crates/members/src/list.rs
backend/crates/members/src/invite.rs
backend/crates/members/src/change.rs
backend/crates/members/src/accept.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/openapi.rs
backend/crates/api/src/error_response.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/health.rs
backend/crates/api/src/routes/meta.rs
backend/crates/api/src/routes/auth.rs
backend/crates/api/src/routes/organization.rs
backend/crates/api/src/routes/audit.rs
backend/crates/api/src/routes/members.rs
backend/crates/api/tests/contract.rs
backend/crates/server/src/main.rs
contract/openapi.json
```

```lightjob-gate
docker compose -f infra/docker-compose.yml up -d --wait
cargo fmt --manifest-path backend/Cargo.toml --all -- --check
cargo clippy --manifest-path backend/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml --workspace --locked
node tools/check-file-size.mjs
```

## Requirements

R1: Dependency. Add `utoipa` at its current major version, 6, as a workspace dependency with the features the types need: `uuid`, plus the derive macros. No other new external crate. Only the crates that define contract types depend on it: kernel, auth, org, commands, members and api.

R2: Kernel types.
- **`MembershipRole`.**
  - Derives `Serialize` and `Deserialize` with `#[serde(rename_all = "lowercase")]`. The serialized values must equal `as_str()`: `owner`, `admin`, `member`, `bookkeeper`, `readonly`.
  - Derives `ToSchema`, so it appears in the contract as a string enum with exactly those five values.
  - `FromStr` and `as_str` stay as they are.
- **`TenantId` and `UserId`.** Each implements `ToSchema` as `type: string, format: uuid`. Their serialized form stays a plain UUID string.
- **Unit tests** check that serde serialization of every role equals `as_str()`, and that each role round-trips.

R3: Remove the duplicate role helpers.
- Delete `role_as_str` in `auth/src/account.rs` and `role_name` in members, together with their `serialize_with` attributes.
- The role fields keep the same JSON output: the lowercase strings.
- Existing tests that compare JSON must keep passing unchanged.

R4: Schemas on contract types. Every type that crosses HTTP derives `ToSchema`.

| Where | Types |
|---|---|
| `auth` | `Account`, `AccountUser`, `AccountOrganization` |
| `org` | `RenamedOrganization` |
| `commands` | `AuditEntry` |
| `members` | `Member`, `Invitation`, `Invited`, `Accepted`, `Done` |
| api request bodies | `RegisterBody`, `LoginBody`, `SwitchBody`, `RenameBody`, invitation body, `RoleBody`, `AcceptBody` |
| api response bodies | `SessionBody`, `IssuedBody`, `MembersBody`, `InvitationsBody`, `AuditBody`, the meta and health/ready bodies |

- Timestamps that are RFC 3339 strings get `format: date-time`.
- `AuditEntry.input` is a free-form JSON object.
- Password fields in the request bodies are marked `format: password`.

R5: Error schema (`error_response.rs`).
- `ErrorResponse { error: ErrorDetail { code, message, request_id, fields?: [FieldErrorBody { field, code, message }] } }` derives `ToSchema`. It must match exactly what `render_error` emits today.
- If the current code builds that JSON ad hoc, introduce these structs and render through them, with byte-identical output. The existing HTTP tests prove this.

R6: Operations. Every route below gets a `#[utoipa::path]` with the following:
- **Fields:** method, path, `tag`, a request body where there is one, and path or query parameters, typed (`user_id`/`id` as UUID, `limit` as an integer).
- **Responses:** each success response with its schema, plus a `default` response using `ErrorResponse`.
- **Security:**
  - Routes that need a session declare `session_cookie`.
  - State-changing routes that need a session declare both `session_cookie` and `csrf_header`.
  - `register` and `login` declare none.

| Method | Path | Success |
|---|---|---|
| GET | `/health` | 200 |
| GET | `/ready` | 200, 503 |
| GET | `/api/v1/meta` | 200 |
| POST | `/api/v1/auth/register` | 201 |
| POST | `/api/v1/auth/login` | 200 |
| POST | `/api/v1/auth/logout` | 204 |
| GET | `/api/v1/auth/session` | 200 |
| POST | `/api/v1/auth/switch-organization` | 200 |
| PATCH | `/api/v1/organization` | 200 |
| GET | `/api/v1/audit` | 200 |
| GET | `/api/v1/members` | 200 |
| GET | `/api/v1/members/invitations` | 200 |
| POST | `/api/v1/members/invitations` | 201 |
| DELETE | `/api/v1/members/invitations/{id}` | 204 |
| PATCH | `/api/v1/members/{user_id}` | 200 |
| DELETE | `/api/v1/members/{user_id}` | 204 |
| POST | `/api/v1/invitations/accept` | 200 |

R7: Document (`api/src/openapi.rs`).
- **Function.** `pub fn openapi() -> utoipa::openapi::OpenApi` gathers all R6 operations and all schemas.
- **Info.** `info` is built explicitly with `title = "api"`, the api crate version as `version`, and the description. It has no license or contact entries, so nothing comes from empty Cargo metadata.
- **Security schemes:**
  - `session_cookie`: `apiKey`, in `cookie`, name `session`.
  - `csrf_header`: `apiKey`, in `header`, name `x-csrf-token`.
- **Description.** The document explains that in production the cookie is called `__Host-session`.
- **Output.** `pub fn openapi_json() -> Result<String, serde_json::Error>` returns pretty-printed JSON with a trailing newline. Serialization can fail, and that error is propagated, not hidden. `server openapi` reports it on stderr and exits 1. The serving route renders it as the standard 500 internal error.

R8: Serving.
- `GET /api/v1/openapi.json` returns the document with `content-type: application/json`, but only when the environment is not `production`. In production the route does not exist, so the request gets the standard JSON 404.
- This route is not part of the document.

R9: Generating. `server openapi <path>` writes `openapi_json()` to `<path>` and exits 0.
- It does not load settings, connect to the database or migrate.
- On a write error it prints the error to stderr and exits 1.
- Writing the file from Rust keeps it byte-exact LF on every OS, with no shell redirection involved.

R10: Contract file. `contract/openapi.json` is committed at the repository root and is generated by `server openapi contract/openapi.json`.

R11: Drift check (`api/tests/contract.rs`).
- **Drift.** Parse `contract/openapi.json` and `openapi()` as `serde_json::Value` and assert they are equal. On mismatch, the failure message names the regenerate command from R9.
- **Coverage.** The set of `(method, path)` pairs in the document equals exactly the 17 pairs in R6.
- **Security.** Every operation except `/health`, `/ready`, `/api/v1/meta`, `register` and `login` declares `session_cookie`. Every non-GET operation among those also declares `csrf_header`.
- **Role enum.** The `MembershipRole` schema enum is exactly the five role strings.
- **Serving.** `GET /api/v1/openapi.json` returns 200 in `development`. In `production` it returns 404 as JSON.

## Edge cases

E1: Changing a response type without regenerating the contract fails `cargo test` with the regenerate hint. The worker shows this once in the delivery notes by describing the failing run; no commit is needed for it.
E2: The roles serialize to identical JSON before and after R3. The existing auth and members HTTP tests pass without changes.
E3: Error bodies are unchanged byte for byte. The existing error tests in `api/tests/http.rs` pass without changes.
E4: `server openapi <path>` works with no `APP_DATABASE_URL` set and no database running.
E5: The document contains no product name. A test asserts that `info.title == "api"` and that the string from `app.toml`'s `name` does not appear in the generated JSON.
E6: The document contains no example secrets: no session or invitation token values.

## Deviations
None.
