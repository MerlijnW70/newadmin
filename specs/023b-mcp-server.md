# 023b: MCP Server (Streamable HTTP)

## Overview
External AI agents, such as Claude Desktop, Claude Code or any client that speaks the **Model Context Protocol**, can now work in the books through one endpoint, `/mcp`. They use the agent grants from 023a: `Authorization: Bearer agt_…`.

| MCP method | Behaviour |
|---|---|
| `initialize` | Version negotiation and capabilities. Only `tools` is offered. |
| `notifications/initialized` | Accepted with 202. |
| `ping` | Returns `{}`. |
| `tools/list` | The tools this principal may use (023a `allows`), with name, description, JSON input schema and annotations. |
| `tools/call` | A **read** tool runs and returns its JSON. A **write** tool never applies directly: it becomes a one-step **proposal** with origin `mcp`. The 019 autonomy policy then settles it as usual: review, auto-notify or autonomous. The result tells the agent what happened. |

Every call is audited as the agent: actor kind `agent`, plus the grant id. Calls are rate-limited per grant.

**Transport.** This is the MCP **Streamable HTTP** transport. Clients send JSON-RPC 2.0 messages with `POST /mcp` and get `application/json` replies; no server-initiated streaming is needed. `GET /mcp` answers 405, which tells clients that no SSE stream is offered. **Supported protocol versions:** `2025-11-25`, `2025-06-18` and `2025-03-26`, newest first.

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
backend/migrations/0032_agent_rate.sql
backend/crates/commands/src/lib.rs
backend/crates/commands/src/execute.rs
backend/crates/commands/src/batch.rs
backend/crates/tools/src/dispatch.rs
backend/crates/tools/src/registry.rs
backend/crates/proposals/src/settle.rs
backend/crates/agents/src/lib.rs
backend/crates/agents/src/rate.rs
backend/crates/agents/tests/rate.rs
backend/crates/mcp/Cargo.toml
backend/crates/mcp/src/lib.rs
backend/crates/mcp/src/jsonrpc.rs
backend/crates/mcp/src/protocol.rs
backend/crates/mcp/src/tools.rs
backend/crates/mcp/src/call.rs
backend/crates/mcp/tests/protocol.rs
backend/crates/mcp/tests/call.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/mcp.rs
backend/crates/api/src/session/csrf.rs
backend/crates/api/tests/mcp_http.rs
backend/crates/api/tests/contract.rs
backend/crates/config/src/lib.rs
backend/crates/server/Cargo.toml
backend/crates/server/src/worker.rs
backend/crates/config/src/settings.rs
backend/crates/config/src/mcp.rs
backend/crates/config/tests/mcp.rs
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

R1: JSON-RPC (`mcp/src/jsonrpc.rs`).
- Parse a single JSON-RPC 2.0 request or notification.
- Requests have `"jsonrpc":"2.0"`, a string or integer `id`, a `method` and optional `params`.
- Notifications have no `id`.
- JSON arrays (batches) are rejected with `-32600`. Invalid JSON gives `-32700`, an unknown method `-32601` and invalid params `-32602`.
- Error objects are `{ code, message }`, and the message never contains internal details.
- A response echoes the request id.

R2: Protocol (`mcp/src/protocol.rs`).

**`initialize`**
- If the client's `protocolVersion` is supported, it is echoed. Otherwise the newest supported version is returned.
- The result is `{ protocolVersion, capabilities: { tools: { listChanged: false } }, serverInfo: { name: <identity app name>, version: <crate version> }, instructions }`.
- `instructions` is a short fixed English text: write tools create proposals that a person may need to approve.

**Other methods**
- `notifications/initialized` and other notifications get HTTP 202 with no body.
- `ping` returns `{}`.

**Version header**
- After initialize, requests may carry `MCP-Protocol-Version`.
- If it is present and unsupported, the answer is HTTP 400.
- If it is absent, `2025-03-26` is assumed, as the specification says.

R3: Tool list (`mcp/src/tools.rs`).
- `tools/list` returns every `ToolSpec` for which `AgentPrincipal::allows` is true, in registry order.
- Each entry has `name`, `description`, `inputSchema` (`ToolSpec.input_schema`, an object schema) and `annotations: { readOnlyHint, destructiveHint: false, idempotentHint, openWorldHint: false }`.
  - `readOnlyHint` is true for `Effect::Read`.
  - `idempotentHint` is true for reads.
- There is no pagination; the list is complete. `nextCursor` is omitted.

R4: Tool calls (`mcp/src/call.rs`).

**Checks**
- `params: { name, arguments }`.
- An unknown tool, or a tool this principal is not allowed to use, gives a JSON-RPC error `-32602` with the message `unknown tool`. The same message is used for both, so the allowlist is not revealed.

**Read tools**
- They run through `tools::dispatch` as the agent actor, with the grant attached to the audit trail when the read is audited.
- Result: `{ content: [{ type: "text", text: <compact JSON> }], structuredContent: <the JSON object>, isError: false }`.
  - When the output is a JSON array rather than an object, `structuredContent` is `{ "items": [...] }`.

**Write tools**
- `CreateProposal { summary: "<tool> via <grant name>", steps: [{ tool, input: arguments }], rationale: None, origin: Mcp, model: None, usage_id: None }` is executed as the agent actor, with the grant attached.
- Then `proposals::settle` runs. A settled proposal is never approved by the agent itself: an auto-approval comes from the organization's policy (019) and is recorded as `auto_approved`.
- The result text and `structuredContent` give `{ proposal_id, status, approval }`, plus `outputs` when the proposal was applied.

**Errors**
- A domain error from a tool (`AppError`, for example a validation error) becomes a tool result with `isError: true`.
- The text holds the stable error code and its English message, plus `fields` for validation errors.
- It is not a JSON-RPC error, so the agent can correct itself.

**Plumbing**
- `commands::execute_with(db, actor, tenant, role, trail, cmd)` is added.
- `tools::dispatch_with(…, trail)` is added.
- `execute` and `dispatch` delegate to them with the default trail, so existing callers are unchanged.
- `Batch::with_audit_trail(trail)` sets the whole `AuditTrail` at once, for `execute_with`.

R5: Rate limit (`agents/src/rate.rs`, migration `0032_agent_rate.sql`).
- `agent_rate (grant_id uuid, window_start timestamptz, count int)`, with the primary key `(grant_id, window_start)` and the system role. A one-minute fixed window is updated atomically with an upsert.
- The limit is `APP_MCP_CALLS_PER_MINUTE`: default 120, range 1..=10000, read in `config/src/mcp.rs`.
- Only `tools/call` counts. Above the limit the answer is HTTP 429 with `Retry-After` set to the seconds left in the window, and the tool does not run.
- `agents::prune_rate(db)` deletes windows older than one day. The server's background worker (`server/src/worker.rs`, from 022a) calls it at most once an hour.

R6: HTTP endpoint (`routes/mcp.rs`).

**Requests**
- `POST /mcp` uses `AgentAuth` (023a): 401 with `WWW-Authenticate: Bearer error="invalid_token"` without a valid token.
- `Content-Type` must be `application/json` (415 otherwise).
- `Accept` must include `application/json` or `*/*` (406 otherwise).
- The body limit is the general one.
- A request answers 200 `application/json`. A notification answers 202.
- A body that is not valid JSON-RPC (`-32700` or `-32600`) answers HTTP 400 with the JSON-RPC error body.

**Other methods:** `GET /mcp` and `DELETE /mcp` answer 405 with `Allow: POST`.

**Origin check against DNS rebinding**
- A present `Origin` header must equal `APP_PUBLIC_ORIGIN` (030e) or be listed in `APP_MCP_ALLOWED_ORIGINS` (comma-separated, read in `config/src/mcp.rs`). Otherwise the answer is 403.
- Requests without `Origin` are allowed; agents run outside browsers.

**Exemptions**
- `/mcp` is exempt from CSRF, because it uses a bearer token and no cookie.
- It is exempt from the idempotency middleware: JSON-RPC ids already distinguish calls.

**Contract:** the MCP endpoint is not part of the OpenAPI contract. `contract.rs` asserts that `/mcp` is absent, and `.env.example` documents both variables.

R7: Tests.

| File | Covers |
|---|---|
| `mcp/tests/protocol.rs` | every R1 error code; initialize version negotiation; notifications; ping |
| `mcp/tests/call.rs` | read tool output shapes; a write tool becomes a pending proposal under a review policy; it is auto-applied under an autonomous policy, with `approval = auto_approved` and the audit actor `agent` with the grant id; a validation error gives `isError`; an unknown or disallowed tool gives the same `-32602` |
| `agents/tests/rate.rs` | the window, the limit, `Retry-After` seconds, and that a different grant is independent |
| `api/tests/mcp_http.rs` | the full session over HTTP; 401, 403 origin, 405, 406, 415, 429; the version header; E1–E4 |
| `config/tests/mcp.rs` | R5 and R6 configuration |

## Edge cases

E1: Read-only grant. A grant with only `tools:read` sees no write tools in `tools/list`, and calling one gives `-32602 unknown tool`.

E2: Role ceiling. A `readonly` member's grant with `tools:propose` still sees no write tools.

E3: The agent never self-approves. Under a review policy, a write call leaves the proposal `pending`. Nothing in `/mcp` can approve it; only a person through the existing proposal routes can.

E4: Revocation mid-session. After the grant is revoked, the next `/mcp` request gets 401, even within an initialized session.

## Deviations
None.
