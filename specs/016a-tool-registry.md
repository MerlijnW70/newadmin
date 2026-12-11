# 016a: AI Tool Registry Generated from Commands (No LLM Yet)

## Overview
First step of the AI layer (ROADMAP 016, ARCHITECTURE §6.1). A new crate `tools` turns existing commands and read queries into **tools**: a name, an English description for the model, the permission, an effect (`read` or `write`), and a self-contained **JSON Schema** of the input, derived from the Rust type with utoipa. New functionality becomes available to the AI by adding one line to the registry.

This job only builds the registry, the typed dispatcher and a listing endpoint. There is no LLM call, no proposal, and no HTTP endpoint that runs a tool. Those come in 016b (proposal and approval) and 016c (Claude gateway).

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name.
- Fictional test data only.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/crates/tools/Cargo.toml
backend/crates/tools/src/lib.rs
backend/crates/tools/src/registry.rs
backend/crates/tools/src/schema.rs
backend/crates/tools/src/dispatch.rs
backend/crates/tools/src/read.rs
backend/crates/tools/tests/registry.rs
backend/crates/tools/tests/dispatch.rs
backend/crates/clients/Cargo.toml
backend/crates/clients/src/commands.rs
backend/crates/clients/src/query.rs
backend/crates/documents/Cargo.toml
backend/crates/documents/src/header.rs
backend/crates/documents/src/lines.rs
backend/crates/documents/src/query.rs
backend/crates/invoicing/Cargo.toml
backend/crates/invoicing/src/issue.rs
backend/crates/invoicing/src/credit.rs
backend/crates/invoicing/src/convert.rs
backend/crates/invoicing/src/quote.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/ai.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/contract.rs
backend/crates/api/tests/ai_tools_http.rs
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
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

R1: Schemas on inputs.
- Derive `utoipa::ToSchema` on these command structs, changing nothing else about them:
  - `CreateClient`, `UpdateClient`, `ArchiveClient`, `RestoreClient`;
  - `CreateDocument`, `UpdateHeader`, `AddLine`, `UpdateLine`, `RemoveLine`, `MoveLine`;
  - `IssueInvoice`, `CreditInvoice`, `ConvertQuote`, `SendQuote`, `AcceptQuote`, `DeclineQuote`.
- Derive `ToSchema` on `clients::ListQuery` and `documents::DocumentQuery`.
- Add `utoipa` to a crate's dependencies only where it is missing.
- Existing HTTP behaviour and the existing contract operations do not change.

R2: Crate `tools`.

Add it to the workspace members and the workspace dependencies.
- It depends on: `kernel`, `db`, `commands`, `clients`, `documents`, `invoicing`, `serde`, `serde_json`, `utoipa` and `uuid` (for `IdInput`).
- Its dev-dependencies follow `clients/Cargo.toml`: `db` with feature `testing` and `tokio`. `sqlx` may be added as a dev-dependency only if a test needs it.

R3: Registry (`registry.rs`).

**`ToolSpec`**

| Field | Type | Meaning |
|---|---|---|
| `name` | `&'static str` | for a write tool, exactly the command's `NAME` |
| `description` | `&'static str` | one or two English sentences for the model |
| `permission` | `Permission` | for a write tool, exactly `C::PERMISSION` |
| `effect` | `Effect` | `Read` or `Write`, serialized as `"read"` / `"write"` |
| `input_schema` | `serde_json::Value` | see R4 |

**Functions**
- `registry() -> &'static [ToolSpec]`, built once (for example with `std::sync::LazyLock`), in a fixed order.
- `tools_for(role: MembershipRole) -> Vec<&'static ToolSpec>`: the tools whose permission `role_allows`, in registry order.

**The tool set is written exactly once.** One list drives both `registry()` and the dispatcher in R5. A small `macro_rules!` is allowed for this. A tool cannot be in the registry without being dispatchable, or the other way round.

**Write tools:** the 16 commands from R1, with their own names, for example `clients.create` and `documents.issue`.

**Read tools**, defined in `read.rs`:

| Tool | Input | Calls |
|---|---|---|
| `clients.list` | `ListQuery` | `list_clients` |
| `clients.get` | `IdInput { id: Uuid }` | `get_client` |
| `documents.list` | `DocumentQuery` | `list_documents` |
| `documents.get` | `IdInput` | `get_document` |

`clients.*` reads need `ClientsRead`, and `documents.*` reads need `DocumentsRead`.

**Not exposed:** members, organization, locale, numbering and import commands. They are left out on purpose, and a test fixes the exact set of names.

R4: Schema (`schema.rs`).

`input_schema` is a **self-contained** JSON Schema:
- The root is `{"type": "object", ...}`.
- Every referenced component is inlined under a root `$defs`, and every `$ref` reads `#/$defs/<Name>`.
- No `#/components/` reference remains.
- Every `$ref` resolves within the same schema, including refs inside `$defs` (transitively).

Build it from `<T as PartialSchema>::schema()` plus `<T as ToSchema>::schemas(..)`, serialized with `serde_json`.

R5: Dispatch (`dispatch.rs`).

`dispatch(db: &Db, actor: Actor, tenant: TenantId, role: MembershipRole, name: &str, input: Value) -> AppResult<Value>`
- **Unknown name:** `AppError::BadRequest { code: "unknown_tool" }`.
- **Input that does not deserialize** into the tool's type: `AppError::BadRequest { code: "invalid_tool_input" }`. The message carries serde's error text.
- **Write tools** run through `commands::execute` unchanged, so permission checks and audit stay in one place. The audit row records the actor as given; a test uses `ActorKind::Ai` and sees `actor_kind = "ai"`.
- **Read tools** check `role_allows(role, spec.permission)` first, and refuse with `AppError::Denied { code: PERMISSION_DENIED }`. They do not write audit rows.
- The output is the command's or query's result serialized with `serde_json`. Serialization failure is `AppError::Internal`.

R6: HTTP (`routes/ai.rs`).

`GET /api/v1/ai/tools`, for any signed-in member of the current organization.
- Body: `{ "tools": [ { "name", "description", "effect", "input_schema" } ] }` from `tools_for(current.role)`.
- `input_schema` is documented as a free-form object.
- Contract regenerated: 54 operations.

R7: Tests.

**Registry tests (no database)**
- The exact list of 20 tool names, in order.
- Names are unique.
- Every write tool's name and permission equal its command's `NAME` and `PERMISSION`.
- Every `input_schema` satisfies R4: an object root, no `#/components/`, and every `$ref` resolves.
- `CreateClient`'s schema requires `input`, and reaches `kind` and `name` through `$defs`.
- `tools_for(ReadOnly)` contains only read tools.
- `tools_for(Owner)` contains all 20.
- `tools_for(Bookkeeper)` matches `role_allows` for each tool.

**Dispatch tests (database)**
- `clients.create` with `ActorKind::Ai` creates the client, returns it as JSON, and writes an audit row with `actor_kind = "ai"` and `command = "clients.create"`.
- `clients.list` finds it, and `clients.get` returns it.
- `documents.create` then `documents.add_line` work through dispatch.
- An unknown name gives `unknown_tool`.
- A missing required field gives `invalid_tool_input`.
- A read-only role calling `clients.create` gives `permission_denied`, with a `denied` audit row.
- A read-only role can call `clients.list`.
- Another tenant's client is not found through `clients.get`.

**HTTP tests**
- Owner: 200, with 20 tools, each with an object `input_schema`.
- Read-only: only `read` tools.
- Signed out: 401.

## Edge cases

E1: Nested types. The `AddLine` schema reaches `LineInput` through `$defs`, and every nested ref in `LineInput` also resolves.

E2: Optional fields. `IssueInvoice` with only `id` and `expected_version` deserializes, so `issue_date` stays optional.

E3: Write audit. A failing write through dispatch, for example a version conflict, records an `error` audit row with `actor_kind = "ai"`, exactly like the HTTP path.

## Deviations
None.
