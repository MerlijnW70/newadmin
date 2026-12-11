# 023a: Agent Grants and Bearer Tokens

## Overview
The MCP server (023c) and integrations act on behalf of a person, but they are **their own principal**. Every call made by an external agent must be:
- **traceable** to the agent;
- **limited** by scopes, a tool allowlist and an expiry;
- **revocable** at any time;
- **never stronger than the person who granted it.**

This job adds the principal and its credentials. The OAuth 2.1 flow that issues them to third-party clients is 023b. The MCP endpoint that uses them is 023c.

| Concept | What it is |
|---|---|
| **Agent grant** | A person authorizes an agent in one organization, with a name, scopes, an optional tool allowlist and an expiry. Kinds: `personal`, a token the user creates and pastes into an agent's configuration, or `oauth`, which 023b creates. |
| **Scopes** | `tools:read`: read tools only. `tools:propose`: write tools, which always become **proposals** under the 019 autonomy policy. There is no scope that applies writes directly. |
| **Agent token** | An opaque bearer token: `agt_` plus 32 random bytes in base64url. Only its SHA-256 is stored. It is shown once. |
| **Agent actor** | Commands run by an agent are audited with `actor_kind = 'agent'`, the granting user, and the grant id. |

**Effective permission** on every request is the intersection of:
- the user's **current** membership role in that organization;
- the grant's scopes;
- the grant's tool allowlist.

When the membership is removed, the grant stops working immediately.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0031_agent_grants.sql
backend/crates/kernel/src/permissions.rs
backend/crates/commands/src/audit.rs
backend/crates/commands/src/batch.rs
backend/crates/commands/tests/agent_trail.rs
backend/crates/agents/Cargo.toml
backend/crates/agents/src/lib.rs
backend/crates/agents/src/model.rs
backend/crates/agents/src/token.rs
backend/crates/agents/src/grants.rs
backend/crates/agents/src/resolve.rs
backend/crates/agents/tests/grants.rs
backend/crates/agents/tests/resolve.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/agents.rs
backend/crates/api/src/session/mod.rs
backend/crates/api/src/session/bearer.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/contract.rs
backend/crates/api/src/idempotency/middleware.rs
backend/crates/api/tests/agents_http.rs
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

R1: Migration `0031_agent_grants.sql`.

**`agent_grants`** (tenant-scoped, with RLS)

| Column | Definition |
|---|---|
| `id` | uuid PK |
| `tenant_id` | FK organizations |
| `user_id` | FK users; the granting person |
| `kind` | text CHECK in `personal`, `oauth` |
| `name` | text, 1..=60 |
| `client_id` | text NULL; used by 023b |
| `scopes` | text[] NOT NULL; non-empty subset of `tools:read`, `tools:propose` |
| `tool_allowlist` | text[] NULL; null means every tool the scopes and role permit |
| `created_at` | timestamptz |
| `expires_at` | timestamptz NOT NULL |
| `revoked_at` | timestamptz NULL |
| `last_used_at` | timestamptz NULL |

**`agent_tokens`**

| Column | Definition |
|---|---|
| `token_hash` | bytea PK, 32 bytes |
| `grant_id` | FK `agent_grants` ON DELETE CASCADE |
| `kind` | text CHECK in `access`, `refresh` |
| `created_at` | timestamptz |
| `expires_at` | timestamptz |
| `revoked_at` | timestamptz NULL |

Token resolution happens before the tenant is known, so token lookup goes through a system-role function or query, like session lookup.

**Other changes**
- `audit_log.actor_kind` also allows `agent`.
- `audit_log` gains `agent_grant_id uuid NULL`.

R2: Kernel and audit.
- `ActorKind` gains `Agent`, written as `"agent"`.
- `AuditTrail` gains `agent_grant: Option<Uuid>`, written to `audit_log.agent_grant_id`.
- `Batch::with_agent(grant_id)` sets it, in the same way as `with_trail`.

R3: Tokens (`agents/src/token.rs`).
- `AgentToken::generate()`, `encode()` (the `agt_` prefix plus base64url), `parse(&str) -> Option<AgentToken>` (exact prefix and length) and `hash()` (SHA-256).
- The secret never appears in logs, errors or `Debug`.

R4: Grants (`agents/src/grants.rs`).

| Command | Permission | Behaviour |
|---|---|---|
| `agents.create_grant` | `AccountSelf` | Input: name, scopes, an optional tool allowlist, and `expires_in_days` from 1 to 90. Creates a `personal` grant and one `access` token that expires with the grant. Returns the grant view and the encoded token. The token is not stored in the audit input or output. |
| `agents.revoke_grant` | `AccountSelf` for your own grants; `OrgManage` for any grant in the organization | Sets `revoked_at` on the grant and all its tokens. 404 when the grant is not visible. |

**Validation, all 422:**
- `name_invalid`;
- `scopes_invalid`, for an empty or unknown scope;
- `tool_unknown`, for a name in the allowlist that is not in `tools::registry()`;
- `expiry_invalid`.

**Limit:** at most 25 active grants per user per organization, otherwise 409 `grant_limit`.

**Listing:** `list_grants(db, tenant, viewer)` returns the viewer's own grants, or all grants in the organization for `OrgManage`. Each entry has the id, kind, name, scopes, allowlist, the user, `created_at`, `expires_at`, `revoked_at` and `last_used_at`. It never returns a token.

R5: Resolution (`agents/src/resolve.rs`).

`resolve(db, token) -> Result<AgentPrincipal, AppError>` hashes the token and loads it with its grant.

**It fails with 401 `agent_token_invalid` when:**
- the token is unknown, revoked or expired;
- the grant is revoked or expired;
- the user is disabled;
- the user is no longer a member of the grant's organization.

**On success it returns:**
- `AgentPrincipal { grant_id, tenant, user, role, scopes, allowlist }`, where `role` is the user's **current** membership role;
- `actor() -> Actor { user_id: user, kind: Agent }`;
- `allows(tool: &ToolSpec) -> bool`. This is true only when the tool is permitted for `role` (`tools::tools_for`), its effect is covered by the scopes (`Read` needs `tools:read`; `Write` needs `tools:propose`), and it is on the allowlist when there is one.

`last_used_at` is updated at most once a minute per grant.

R6: HTTP.

**Bearer extractor**
- `api/src/session/bearer.rs` provides `AgentAuth(AgentPrincipal)`. It reads only `Authorization: Bearer agt_…`.
- On failure it returns 401 with `WWW-Authenticate: Bearer error="invalid_token"`.
- Cookie sessions never satisfy it, and a bearer token never satisfies the cookie extractors.
- Bearer requests are exempt from CSRF, because they carry no cookie.

**Routes**

| Method and path | Access | Response |
|---|---|---|
| `GET /api/v1/agents/grants` | `CurrentTenant` | the list |
| `POST /api/v1/agents/grants` | `RecentTenant` (030d) | 201 `{ grant, token }`; the token is shown once |
| `DELETE /api/v1/agents/grants/{id}` | `CurrentTenant` | 204 |
| `GET /api/v1/agent/whoami` | `AgentAuth` | grant id, name, organization id, scopes, role, `expires_at` |
| `GET /api/v1/agent/tools` | `AgentAuth` | the tools this principal may use: name, effect and input schema, from `tools::registry()` filtered by `allows` |

The contract gains 5 operations, and the api-client is regenerated.

- The contract documents an HTTP bearer security scheme `agent_bearer`, used by the `/api/v1/agent/*` operations. `contract.rs` expects it for those paths and in `securitySchemes`.
- `/api/v1/agents/` joins the idempotency middleware's user-scoped list. An `Idempotency-Key` there gets 400 `idempotency_not_supported`, so a token is never stored for replay and is never shown twice.

R7: i18n. Add NL and EN for:
- `error.agent_token_invalid`
- `error.scopes_invalid`
- `error.tool_unknown`
- `error.expiry_invalid`
- `error.grant_limit`

R8: Tests.

| File | Covers |
|---|---|
| `agents/tests/grants.rs` | create, list as owner and as a plain member, revoke own, revoke another member's grant with and without `OrgManage`, every validation rule, the limit, and that the token is absent from the audit log |
| `agents/tests/resolve.rs` | every R5 failure; role intersection; scope and allowlist filtering; the `last_used_at` throttle |
| `commands/tests/agent_trail.rs` | `with_agent` writes `actor_kind = 'agent'` and `agent_grant_id` |
| `api/tests/agents_http.rs` | the full flow over HTTP; a bearer token is refused on cookie routes and a cookie on agent routes; `reauth_required` when creating a grant from a stale session; E1–E4 |

## Edge cases

E1: Role downgrade. A grant created by an admin whose role is later lowered to `readonly` only sees the read tools that `readonly` permits, even with `tools:propose`.

E2: Membership removed. After the user is removed from the organization, the token gives 401 at once.

E3: Revocation. After `DELETE`, the token gives 401 at once.

E4: Token secrecy. The encoded token appears only in the 201 response. A search of `audit_log`, `auth_events` and the logs captured in the test finds no `agt_` value.

## Deviations
None.
