# 023c: OAuth 2.1 Authorization Server for MCP (Auth 2027 A6)

## Overview
MCP clients such as Claude Desktop, claude.ai connectors and IDE agents connect through the standard MCP authorization flow, so a user never has to paste a token:

1. The client calls `/mcp` without a token. The server answers 401 with `WWW-Authenticate: Bearer resource_metadata="…"`.
2. The client reads the **Protected Resource Metadata** (RFC 9728), which points to the **Authorization Server Metadata** (RFC 8414).
3. The client **registers itself dynamically** (RFC 7591). Only public clients are allowed, and they authenticate with nothing but PKCE.
4. The client sends the user to `/oauth/authorize` with **PKCE S256** (required), `state`, `scope` and `resource` (RFC 8707). The user signs in if needed and **consents**: the organization, the scopes and the tool allowlist.
5. The client exchanges the code at `/oauth/token` for a short-lived access token and a rotating refresh token.

Consent creates a 023a **agent grant** of kind `oauth`, so everything from 023a and 023b applies unchanged: the role ceiling, scopes, allowlist, audit, revocation and rate limits.

This job is the backend only. The consent screen is a separate minimal web job (023d). Here, the consent decision is an API call that the page will use.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.
- No external network: no fetching of client metadata URLs.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0033_oauth.sql
backend/crates/oauth/Cargo.toml
backend/crates/kernel/src/error.rs
backend/crates/api/src/error_response.rs
backend/crates/mcp/src/call.rs
backend/crates/auth/tests/throttle.rs
backend/crates/oauth/src/lib.rs
backend/crates/oauth/src/metadata.rs
backend/crates/oauth/src/clients.rs
backend/crates/oauth/src/authorize.rs
backend/crates/oauth/src/codes.rs
backend/crates/oauth/src/tokens.rs
backend/crates/oauth/src/pkce.rs
backend/crates/oauth/src/redirect.rs
backend/crates/oauth/tests/clients.rs
backend/crates/oauth/tests/authorize.rs
backend/crates/oauth/tests/tokens.rs
backend/crates/agents/src/lib.rs
backend/crates/agents/src/grants.rs
backend/crates/agents/src/resolve.rs
backend/crates/config/src/lib.rs
backend/crates/config/src/settings.rs
backend/crates/config/src/oauth.rs
backend/crates/config/tests/oauth.rs
backend/crates/auth/src/throttle.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/oauth.rs
backend/crates/api/src/routes/oauth_consent.rs
backend/crates/api/src/routes/mcp.rs
backend/crates/api/src/session/csrf.rs
backend/crates/api/src/idempotency/middleware.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/contract.rs
backend/crates/api/tests/oauth_http.rs
backend/crates/api/tests/mcp_http.rs
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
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

R1: Configuration (`config/src/oauth.rs`).
- The issuer is `APP_PUBLIC_ORIGIN` (030e). OAuth is available only when it is set. Otherwise every OAuth route answers 503 `oauth_unavailable`, and the `/mcp` 401 carries no `resource_metadata`.
- The resource identifier is `<origin>/mcp`.
- Lifetimes:

  | Variable | Default | Range |
  |---|---|---|
  | `APP_OAUTH_ACCESS_TTL_SECS` | 3600 | 300..=86400 |
  | `APP_OAUTH_REFRESH_TTL_DAYS` | 30 | 1..=90 |
  | `APP_OAUTH_GRANT_TTL_DAYS` | 90 | 1..=365 |

- `.env.example` documents them.

R2: Migration `0033_oauth.sql`.

**`oauth_clients`** (system role; not tenant data)

| Column | Definition |
|---|---|
| `id` | uuid PK |
| `client_id` | text UNIQUE; random, 32 bytes base64url |
| `client_name` | text, 1..=100 |
| `redirect_uris` | text[], 1..=10 |
| `created_at` | timestamptz |
| `created_ip` | inet NULL |

**`oauth_codes`**

| Column | Definition |
|---|---|
| `code_hash` | bytea PK |
| `client_id` | text |
| `grant_id` | FK `agent_grants` ON DELETE CASCADE |
| `redirect_uri` | text |
| `code_challenge` | text |
| `resource` | text |
| `expires_at` | timestamptz; 60 s |
| `used_at` | timestamptz NULL |

**`oauth_requests`** (system role)

| Column | Definition |
|---|---|
| `id` | uuid PK |
| `params` | jsonb; the validated authorization request |
| `expires_at` | timestamptz; 10 min |

**Changes to 023a tables**
- `agent_grants` gains `resource text NULL`. It is set for `oauth` grants. The grant name limit becomes 1..=100 for `oauth` grants, which carry the client name, and stays 1..=60 for `personal` grants.
- The throttle prune uses each scope's own window as its retention.
- `agent_tokens` gains:
  - `parent_hash bytea NULL`, linking the refresh rotation chain;
  - `code_hash bytea NULL`, the code that minted the token, so that tokens can be revoked when a code is reused.

R3: Metadata (`oauth/src/metadata.rs`). All metadata routes are public, `GET` and CSRF-exempt.

**Protected resource metadata**
- `GET /.well-known/oauth-protected-resource/mcp` and `GET /.well-known/oauth-protected-resource` both return `{ resource, authorization_servers: [issuer], scopes_supported: ["tools:read","tools:propose"], bearer_methods_supported: ["header"] }`.

**Authorization server metadata**
- `GET /.well-known/oauth-authorization-server` returns:

  | Field | Value |
  |---|---|
  | `issuer` | the issuer |
  | `authorization_endpoint` | `<issuer>/oauth/authorize` |
  | `token_endpoint` | `<issuer>/oauth/token` |
  | `registration_endpoint` | `<issuer>/oauth/register` |
  | `revocation_endpoint` | `<issuer>/oauth/revoke` |
  | `response_types_supported` | `["code"]` |
  | `grant_types_supported` | `["authorization_code","refresh_token"]` |
  | `code_challenge_methods_supported` | `["S256"]` |
  | `token_endpoint_auth_methods_supported` | `["none"]` |
  | `scopes_supported` | the two scopes |
  | `authorization_response_iss_parameter_supported` | `true` |

**`/mcp` challenge**
- `/mcp`'s 401 now carries `WWW-Authenticate: Bearer resource_metadata="<origin>/.well-known/oauth-protected-resource/mcp"`.
- When the token is invalid, it also carries `error="invalid_token"`.

R4: Dynamic client registration (`clients.rs`).

**Request:** `POST /oauth/register` with JSON `{ client_name, redirect_uris, token_endpoint_auth_method? , grant_types?, response_types? }`.

**Rules**
- `token_endpoint_auth_method` must be absent or `none`.
- `grant_types` must be a subset of the two supported types.
- `response_types` must be absent or `["code"]`.

**Redirect URIs** (`redirect.rs`)
- `https://` with a host and no fragment, or loopback `http://127.0.0.1`, `http://[::1]` or `http://localhost`, on any port (RFC 8252).
- No wildcards, and no userinfo.

**Response:** 201 with RFC 7591 fields: `client_id`, `client_id_issued_at`, `client_name`, `redirect_uris`, `grant_types`, `response_types` and `token_endpoint_auth_method: "none"`.

**Errors:** RFC 7591 JSON, with `error` set to `invalid_redirect_uri` or `invalid_client_metadata`.

**Throttle:** 20 registrations per IP per hour, through a new `auth::throttle` scope `oauth_register`. Beyond that, 429.

R5: Authorization request (`authorize.rs`).

`GET /oauth/authorize` validates, in this order:
1. `client_id` is known.
2. `redirect_uri` is registered for the client. It must match exactly, except that the port of a loopback URI may differ (RFC 8252).
3. `response_type=code`.
4. `code_challenge` is present with `code_challenge_method=S256`; the challenge is 43–128 characters from the unreserved set.
5. `scope` is a non-empty subset of the two scopes.
6. `resource` equals the resource identifier.
7. `state` is required.

**Errors**
- Failures of checks 1–2 are shown to the user, never redirected: a 400 JSON body with an `oauth_*` code.
- Later failures redirect to `redirect_uri` with `error`, `error_description`, `state` and `iss` (RFC 9207).

**When valid**
- Store a pending request in `oauth_requests` (R2).
- Answer 302 to `<origin>/oauth/consent?request=<id>`, the web page from 023d.
- The page handles signing in when there is no session.

R6: Consent API (`routes/oauth_consent.rs`).

**`GET /api/v1/oauth/requests/{id}`** (`CurrentUser`)
- Returns the client name, its redirect host, the requested scopes, the tools those scopes would expose to this user, and the user's organizations.
- 410 `oauth_request_expired` when the request has expired or is unknown. `kernel::AppError` gains `Gone { code }`, mapped to HTTP 410 in `error_response`. `render_errors` leaves it as it is. Every exhaustive match on `AppError`, such as `mcp/src/call.rs` `public_message`, gains an explicit `Gone` arm; no wildcard.

**`POST /api/v1/oauth/requests/{id}/decision`** (`RecentTenant`, with CSRF)

The body is one of:
- `{ approve: true, organization_id, tool_allowlist? }`;
- `{ approve: false }`.

On approve:
- Create an `oauth` agent grant in that organization. The user must be a member, otherwise 403. It gets the client id, the client name as its name, the requested scopes (or a subset chosen in the body), the resource, and an expiry of the grant TTL.
- Create a single-use code.
- Delete the request.
- Return `{ redirect_to: <redirect_uri>?code=…&state=…&iss=… }`.

On deny, return `{ redirect_to: …?error=access_denied&state=…&iss=… }`.

Grants are audited as before (`agents.create_grant`, with kind `oauth`).

R7: Token endpoint (`tokens.rs`, `pkce.rs`).

**Request:** `POST /oauth/token`, form-urlencoded, CSRF-exempt and idempotency-exempt.

**`grant_type=authorization_code`**
- Requires `code`, `client_id`, `redirect_uri` and `code_verifier`.
- The code must be unused and unexpired, and must match the client and redirect URI.
- `BASE64URL(SHA256(verifier))` must equal the challenge, compared in constant time.
- The code is marked used.
- It issues an `access` token (access TTL) and a `refresh` token (refresh TTL, capped at the grant's expiry), both linked to the code.
- **Reuse:** if a code is presented again, every token minted from it is revoked, and the answer is `invalid_grant`.

**`grant_type=refresh_token`**
- Requires `refresh_token` and `client_id`.
- The refresh token is rotated: the old one is revoked and a new pair is issued, linked by `parent_hash`.
- **Reuse:** presenting an already-rotated refresh token revokes the whole grant (RFC 9700 reuse detection), and the answer is `invalid_grant`.

**Response:** `{ access_token, token_type: "Bearer", expires_in, refresh_token, scope }` with `Cache-Control: no-store`.

**Errors:** RFC 6749 JSON `{ error, error_description }`, with `error` set to `invalid_request`, `invalid_grant`, `unsupported_grant_type` or `invalid_client`.

**Throttle:** 60 requests per IP per minute.

R8: Revocation. `POST /oauth/revoke` (RFC 7009), form-urlencoded with `token` and `client_id`. It revokes a refresh token (and its grant's access tokens) or an access token. It always answers 200, even for an unknown token.

R9: Resolution (`agents/src/resolve.rs`). For `oauth` grants, `resolve` also requires `grant.resource` to equal the configured resource identifier. Tokens for another audience get 401.

R10: Contract and i18n.
- The JSON consent routes (R6) are in the OpenAPI contract, with the api-client regenerated.
- The protocol endpoints (`/.well-known/*` and `/oauth/*`) are not in the contract, and `contract.rs` asserts their absence.
- Add NL and EN for `error.oauth_unavailable`, `error.oauth_request_expired`, `error.oauth_client_unknown` and `error.oauth_redirect_uri_invalid`.

R11: Tests.

| File | Covers |
|---|---|
| `oauth/tests/clients.rs` | every R4 rule and redirect URI case |
| `oauth/tests/authorize.rs` | every R5 check, in order, and whether each failure is shown or redirected |
| `oauth/tests/tokens.rs` | the code exchange; PKCE mismatch; expired code; code reuse revokes tokens; refresh rotation; refresh reuse revokes the grant; `no-store`; revocation |
| `api/tests/oauth_http.rs` | the full flow from the 401 challenge through metadata, registration, authorize, consent decision, token, a `/mcp` call with that token, refresh and revoke; consent requires `reauth_required` when the session is stale; E1–E4 |
| `api/tests/mcp_http.rs` | the `resource_metadata` challenge |

## Edge cases

E1: Authorization code interception. Without the original `code_verifier`, an intercepted code is useless: `invalid_grant`.

E2: Open redirect. An unregistered `redirect_uri` is never redirected to; the user sees a 400 page.

E3: Audience. An `oauth` grant whose resource differs from this server's (simulated by changing the stored value) is rejected at `/mcp`.

E4: Consent role ceiling. A `readonly` member who approves `tools:propose` still gets only read tools at `/mcp` (023a E1).

## Deviations
None.
