# 031d: Tool tests derive counts and positions from the registry

## Overview
Adding one AI tool in job 107 (029) broke hard-coded tool counts, slice indices and read-only lists in **11 test files** outside its scope, and needed four scope questions. The tests pinned the same fact, the registry's contents, in many places.

Structural fix: the full tool list and the read-only list are pinned **once**, in `tools/tests/registry.rs`. Every other test derives what it needs from `tools::registry()` and `tools::tools_for(role)`, or looks a tool up **by name**. After this job, adding a tool changes `tools/src/registry.rs`, `tools/tests/registry.rs` and that tool's own tests, and nothing else.

Test-only, apart from a small lookup helper. No behaviour changes.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Never squeeze code to fit a size limit.

```lightjob-scope
backend/crates/tools/src/lib.rs
backend/crates/tools/src/registry.rs
backend/crates/tools/tests/registry.rs
backend/crates/tools/tests/mail_tools.rs
backend/crates/tools/tests/reminder_tools.rs
backend/crates/tools/tests/bank_tools.rs
backend/crates/tools/tests/inbox_tools.rs
backend/crates/tools/tests/peppol_tools.rs
backend/crates/tools/tests/price_tools.rs
backend/crates/agents/tests/resolve.rs
backend/crates/mcp/tests/call.rs
backend/crates/api/tests/agents_http.rs
backend/crates/api/tests/ai_tools_http.rs
backend/crates/api/tests/autonomy_http.rs
backend/crates/api/tests/mcp_http.rs
backend/crates/api/tests/oauth_http.rs
backend/crates/api/tests/reminders_http.rs
backend/crates/api/tests/support/tool_names.rs
backend/crates/proposals/tests/autonomy.rs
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

R1: Lookup. `tools::tool(name: &str) -> Option<&'static ToolSpec>` in `registry.rs`, re-exported from `lib.rs`. It finds a tool by name; nothing else about the registry changes.

R2: The single pinned place, `tools/tests/registry.rs`.
- It keeps the full ordered `NAMES` list.
- It adds the ordered read-only list (the tools `tools_for(ReadOnly)` returns), asserted there.
- It also asserts which tools are write tools under autonomy, where `autonomy_http` previously counted them (25).

R3: Every other test in scope stops pinning registry facts:

| Pattern | Replaced by |
|---|---|
| a slice or index into `registry()` or a names list (`names[34..]`, `registry()[31]`) | lookup by name with `tool(name)`, or filtering by name prefix where the test means "the `reminders.*` tools" |
| a total (`tools.len() == 37`, `listed.len() == 11`, `READ_TOOLS = 11`) | a comparison with the same set derived from `registry()` or `tools_for(role)`, by name and in order where the HTTP or MCP layer promises an order |
| a duplicated `READONLY_TOOLS` list (`agents/tests/resolve.rs`, `api/tests/agents_http.rs`) | `tools_for(MembershipRole::ReadOnly)` names |
| the autonomy count of 25 (`api/tests/autonomy_http.rs`, `proposals/tests/autonomy.rs`) | the autonomy write set derived from the registry |

Each test still checks what it checked before: the layer under test (HTTP, MCP, OAuth scopes, grants) exposes exactly the registry's set for that role or scope. Only the source of the expected value changes. A test may still name the specific tool it is about, for example `reminders.list`.

Shared helpers for the API tests, `role_tools(role)` and `listed_names(&Value)`, go in `api/tests/support/tool_names.rs`. Test files include it with `#[path]`, like `support/auth_client.rs`. This keeps files that are already at the 500-line limit within it.

R4: Proof that adding a tool now touches only the pinned place. In a scratch branch that is **not delivered**, add a dummy read tool at the start of the registry and run `cargo test --workspace`. Only `tools/tests/registry.rs` may fail. Report the result in the notes.

## Edge cases

E1: Order. Where an endpoint promises the registry order (MCP `tools/list`, `GET /ai/tools`), the derived comparison keeps the order. Where it promises none, compare as sets.

## Deviations
None.
