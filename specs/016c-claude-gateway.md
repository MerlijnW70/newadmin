# 016c: Claude Gateway and Agent Turn (Demo Mode Without a Key)

## Overview
Third step of the AI layer (ARCHITECTURE §6.3). A new crate `ai` adds four pieces:
- **A thin, owned client** for the Claude Messages API over `reqwest`. There is no official Rust SDK.
- **A `Provider` trait** behind which that client sits, so tests and a later second provider can plug in.
- **A deterministic demo provider**, used when no API key is configured.
- **One agent turn.** The user sends a message. The model may call **read** tools, which run immediately. A **write** tool call is never run: it becomes a step of a **proposal** (016b), which the human approves later. The model is told that a recorded write step can be referenced by a later step with `{"$step": n, "$pointer": "/id"}`.

Token usage is logged per tenant.

**The owner has no API key yet.** The default is demo mode, and **no test makes a real network call to the Claude API**: the live client is tested against a local mock server.

**Not in this job:**
- No conversation history across turns. Each chat call is one turn.
- No streaming.
- No UI.
- No i18n for error codes. As before, those come with client-side handling.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name, in code or in the prompt.
- Fictional test data only.
- No real API key anywhere: tests use `test-key-not-real`.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0018_ai_usage.sql
backend/crates/config/src/lib.rs
backend/crates/config/src/settings.rs
backend/crates/config/src/ai.rs
backend/crates/ai/Cargo.toml
backend/crates/ai/src/lib.rs
backend/crates/ai/src/provider.rs
backend/crates/ai/src/claude.rs
backend/crates/ai/src/demo.rs
backend/crates/ai/src/names.rs
backend/crates/ai/src/prompt.rs
backend/crates/ai/src/agent.rs
backend/crates/ai/src/usage.rs
backend/crates/ai/tests/names.rs
backend/crates/ai/tests/claude_http.rs
backend/crates/ai/tests/agent.rs
backend/crates/ai/tests/support/mod.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/ai.rs
backend/crates/api/src/routes/ai_chat.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/ai_chat_http.rs
backend/crates/server/Cargo.toml
backend/crates/server/src/main.rs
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

R1: AI settings (`config/src/ai.rs`).

`AiSettings::from_lookup(lookup, env: Environment) -> Result<AiSettings, ConfigError>` is read separately from `Settings`, so existing `Settings` literals stay unchanged.

| Field | Variable | Default | Rule |
|---|---|---|---|
| `api_key: Option<SecretKey>` | `APP_ANTHROPIC_API_KEY` | none | An empty value counts as none. |
| `base_url` | `APP_ANTHROPIC_BASE_URL` | `https://api.anthropic.com` | Same rule as the Rompslomp URL: `https://`, or a local `http://` outside production. |
| `model` | `APP_AI_MODEL` | `claude-opus-5-5` | 1..100 characters, from `[a-z0-9.-]` |
| `max_tokens` | `APP_AI_MAX_TOKENS` | 16000 | 1024..=64000 |
| `timeout` | `APP_AI_TIMEOUT_SECS` | 120 | 10..=600 |

**`SecretKey`**
- Its `Debug` and `Display` print `***`.
- `expose()` returns the key. It is used only by the Claude client.

**Shared URL rule**
- Move the Rompslomp URL check into one `pub(crate)` helper in `settings.rs` that takes the variable name, so both settings share it.
- The Rompslomp behaviour and its tests stay unchanged.

R2: Provider (`provider.rs`).

| Type | Fields |
|---|---|
| `MessagesRequest` | `model`, `max_tokens`, `system: String`, `messages: Vec<Message>`, `tools: Vec<ToolDef>` |
| `Message` | `role` (`"user"` / `"assistant"`), `content: Vec<serde_json::Value>` |
| `ToolDef` | `name`, `description`, `input_schema` |
| `MessagesResponse` | `content: Vec<Value>`, `stop_reason: String`, `usage: Usage` |
| `Usage` | `input_tokens`, `output_tokens`, `cache_read_input_tokens`, `cache_creation_input_tokens`, all `u64`, default 0 |

**Raw content blocks.** Content blocks are kept as raw JSON. Every block the model returns, including `thinking` blocks and their signatures, is sent back **unchanged** in the next request of the same turn.

**The trait**
- `pub trait Provider: Send + Sync`, with:
  - `fn mode(&self) -> Mode`, where `Mode` is `Live` or `Demo`, serialized lowercase;
  - `fn model(&self) -> &str`;
  - `fn complete<'a>(&'a self, request: &'a MessagesRequest) -> Pin<Box<dyn Future<Output = AppResult<MessagesResponse>> + Send + 'a>>`.
- `pub type SharedProvider = Arc<dyn Provider>`.

R3: Claude client (`claude.rs`).

`ClaudeProvider::new(settings: &AiSettings) -> AppResult<Option<ClaudeProvider>>` returns `None` without a key. It uses `reqwest` with rustls (the workspace dependency) and the settings' timeout.

**The request** is `POST {base_url}/v1/messages`.
- Headers:
  - `x-api-key`;
  - `anthropic-version: 2026-10-21`;
  - `content-type: application/json`.
- Body: `model`, `max_tokens`, `system`, `messages`, `tools`.
- **No `thinking` field.** The default model has adaptive thinking always on, and sending a budget is rejected.

**Error mapping.** The key never appears in any error, log line or `Debug` output.

| Response | Result |
|---|---|
| 200 | parsed into `MessagesResponse` |
| 401 / 403 | `Conflict { code: "ai_auth_failed" }` |
| 429 | `RateLimited` |
| 500–599 and 529 | `Unavailable` |
| a timeout | `Timeout` |
| a connection error | `Unavailable` |
| 400 / 404 / 413 / 422 | `Internal`, with the API's `error.type` and `error.message` but never the request headers |
| a 200 whose body does not parse | `Internal` |

R4: Demo provider (`demo.rs`).
- `DemoProvider` with `mode() = Demo` and `model() = "demo"`.
- `complete` returns one text block and `stop_reason: "end_turn"`, with zero usage.
- The text is fixed per locale, taken from `MessagesRequest.system`'s locale marker (see R6), or English when absent:
  - nl: "De AI draait in demomodus: er is geen API-sleutel ingesteld. Er is niets gewijzigd."
  - en: "The AI is running in demo mode: no API key is configured. Nothing was changed."
- It never asks for a tool.

R5: Tool names (`names.rs`).

The API's tool names allow only `[a-zA-Z0-9_-]`, 1..64 characters, so map the registry's names:
- `to_api("clients.create") == "clients_create"`;
- `from_api("clients_create") == Some("clients.create")`, looked up in the registry;
- `from_api` returns `None` for unknown names.

A test checks that every registry name maps to a valid, unique API name and round-trips.

R6: Prompt (`prompt.rs`).

`system_prompt(ctx: &PromptContext) -> String` is pure. The text is in English, and it states:
- The assistant helps run the books of the organization `<organization name>`.
- Today's date is `<date>`.
- It replies in `<locale name>`. It includes the marker line `locale: nl` or `locale: en`.
- Read tools run immediately.
- **Write tools are never executed directly.** Each write call is recorded as the next step of one proposal that the user reviews and approves.
- A later step can use an earlier step's output with `{"$step": n, "$pointer": "/id"}` (or `/version`). Step numbers start at 0, in the order of the write calls.
- It must never claim a change has been made. It ends by summarizing the proposal in one or two sentences.

When a document is in context, its JSON (from `get_document`) is appended under a heading.

**Inputs**
- The organization name and the locale come from the database: the organization row, and the user's locale or else the organization default.
- Today's date is `current_date` from the database.

R7: Agent turn (`agent.rs`).

`run_turn(db, provider: &dyn Provider, settings: &AiSettings, user: UserId, tenant, role, input: ChatInput) -> AppResult<ChatOutcome>`
- `ChatInput { message: String, document_id: Option<Uuid> }`. The message is trimmed, 1..=4000 characters, otherwise a field error `message` / `invalid_length`.
- An unknown or foreign `document_id` gives `NotFound`.

**Tools sent.** `tools_for(role)`, mapped with R5. Their descriptions come from the registry, and the input schemas are as in 016a.

**The loop**, at most `MAX_ROUNDS = 8` provider calls:
1. Call `complete`, and add the usage to the totals.
2. Append the response as an assistant message, with its content unchanged.
3. If `stop_reason != "tool_use"`, stop.
4. For **each** `tool_use` block, in order, add one `tool_result` block to a single user message:
   - **Unknown tool name:** `is_error: true`, with content `unknown_tool`.
   - **Read tool:** run it with `dispatch`, as actor `{ user, Ai }`. The content is the output JSON as a string. A dispatch error gives `is_error: true` with content `<code>: <message>`.
   - **Write tool:** do **not** run it. Record `{ tool, input }` as step `n`, the number of write calls so far. The content is: `Recorded as step <n> of the proposal. It runs only after the user approves. Its output is not available now; reference it as {"$step": <n>, "$pointer": "/id"}.`
5. Continue the loop.

**Reaching `MAX_ROUNDS`** while the model still asks for tools stops the loop with `limit_reached = true`.

**After the loop**
- `reply` is the text blocks of the **last** assistant message, joined with a blank line.
- If any steps were recorded, create a proposal by running `proposals::CreateProposal` through `commands::execute` with actor `{ user, Ai }`. The summary is the reply's first 500 characters, or `"AI proposal"` when the reply is empty.
- A validation or permission error from `CreateProposal` does not fail the turn: it is returned as `proposal_error: Some(code)`, and `proposal` is `None`.

**`ChatOutcome`**: `mode`, `model`, `reply`, `proposal: Option<Proposal>`, `proposal_error: Option<String>`, `rounds`, `limit_reached`, `usage`.

R8: Usage log (`usage.rs`, migration `0018_ai_usage.sql`).
- **Table `ai_usage`:** `id`, `organization_id`, `user_id`, `mode`, `model`, `rounds`, `input_tokens`, `output_tokens`, `cache_read_input_tokens`, `cache_creation_input_tokens`, `created_at`.
  - The token columns are `bigint`.
  - Row-level security (ENABLE and FORCE) with select and insert tenant policies, grants to `app_tenant`, and an index on `(organization_id, created_at DESC)`.
- Every completed turn writes one row, with totals summed over its rounds, in demo mode too. A turn that fails with a provider error still writes its row with what was used before the error, and then returns the error.

R9: Wiring.
- `AppState` gets `pub ai: SharedProvider`.
  - `AppState::new` sets the demo provider, so the existing call sites are unchanged.
  - `AppState::with_ai(self, provider) -> Self` replaces it, and `AppState::with_ai_settings(self, AiSettings) -> Self` stores the settings, with defaults until set.
- `server/src/main.rs`:
  - reads `AiSettings`, failing on invalid values like the other settings;
  - uses `ClaudeProvider` when a key is set, otherwise demo;
  - logs `ai mode = live|demo` and the model, never the key.

R10: HTTP (`routes/ai_chat.rs`, `routes/ai.rs`).
- `POST /api/v1/ai/chat` with `{ message, document_id? }` returns 200 with the `ChatOutcome`.
  - Any signed-in member may call it; the tools are filtered by role.
  - The route group uses `AiSettings.timeout` plus 30 seconds as its timeout, so the provider times out first.
  - The proposal is documented with the 016b `Proposal` schema.
- `GET /api/v1/ai/status` returns `{ mode, model }`.
- Contract regenerated: 62 operations. The list in `tests/support/operations.rs` is extended.

R11: Tests.

**`ai/tests/names.rs`**
- R5.
- R6: the prompt contains the organization name, the date and the locale marker, the "never executed directly" sentence, and the document JSON when given.

**`ai/tests/claude_http.rs`**, against a local axum mock in `tests/support/mod.rs` as in `rompslomp/tests/mock.rs`:
- the exact headers, and the absence of `thinking`;
- the body shape;
- a 200 is parsed;
- each R3 error row;
- a timeout;
- the key never appears in the `Debug` output of the settings, the provider or any error.

**`ai/tests/agent.rs`**, with a scripted in-test `Provider` that returns queued responses and records every request:
- E1 to E7.

**`api/tests/ai_chat_http.rs`**
- E8.
- `GET /ai/status` in demo mode.
- 401 signed out.
- 422 for an empty message.

**`config`**
- R1 defaults, ranges and URL rules.
- `SecretKey` redaction.

## Edge cases

E1: Demo. A demo turn in nl returns the nl demo text, `mode: "demo"`, no proposal, and one usage row with zeros. No data changes.

E2: Read loop.
- **Script:** `tool_use clients_list {}`, then `end_turn` with text.
- **Result:**
  - the second request contains the first response's content unchanged, including a `thinking` block with a signature;
  - then one user message with a `tool_result` whose content lists the fictional client;
  - `rounds == 2`;
  - no proposal;
  - no audit row from the read.

E3: Write becomes a proposal.
- **Script:** `clients_create` (a fictional client), then `documents_create` with `header.client_id = {"$step":0,"$pointer":"/id"}`, then `end_turn`.
- **Result:**
  - a `pending` proposal with 2 steps in that order;
  - the summary is the reply;
  - **no client and no document exist** until the proposal is applied;
  - applying it with 016b's `apply_proposal` creates both.

E4: Bad tool calls. An unknown tool name, and a read tool with invalid input, give `is_error` tool results, and the loop continues to `end_turn`.

E5: Round limit. A script that always asks for `clients_list` stops after 8 calls with `limit_reached: true`, and a usage row with `rounds = 8`.

E6: Role. A read-only member's request carries only read tools. A `clients_create` call from the script is recorded, but `CreateProposal` refuses it with `permission_denied`, which comes back as `proposal_error`.

E7: Provider error. A script whose second call returns `Unavailable` makes the turn fail with `Unavailable`. A usage row with the first round's tokens remains.

E8: HTTP.
- In demo mode, `POST /ai/chat` gives 200 with `mode: "demo"`.
- With a scripted provider injected through `with_ai`, the E3 flow over HTTP returns the proposal, and `GET /ai/proposals/{id}` shows it `pending`.

## Deviations
None.
