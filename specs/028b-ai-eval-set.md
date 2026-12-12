# 028b: AI eval set (golden cases, replayed in CI, live only on request)

## Overview
The roadmap asks for an eval set in CI: golden invoices, bank lines and NL/EN commands, each with its **expected proposal**. This job builds:
1. **The golden cases**, as data files in the repo. They are fictional.
2. **A harness** that runs each case through the real pipeline:
   - extraction (027c);
   - chat (`ai::run_turn`);
   - bank reconciliation (`ai::reconcile_statement`).

   It compares the resulting proposal with the expected one.
3. **Replay mode** (in the gate, offline). Each case has recorded model responses; a `ReplayProvider` returns them in order. This proves that the pipeline (prompt, parsing, validation, the proposal mapping) still produces the expected proposal. No network.
4. **Live mode** (only when the owner runs it, never in the gate). The command is `server eval --live [--model <id>] [--record]`. It calls the real API with the configured key, prints a metrics report and, with `--record`, refreshes the recorded responses.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.
- Workers never call a real API; live mode is built, but tested only with the mock HTTP server.
- Never squeeze code to fit a size limit.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/crates/evals/Cargo.toml
backend/crates/evals/src/lib.rs
backend/crates/evals/src/case.rs
backend/crates/evals/src/replay.rs
backend/crates/evals/src/run.rs
backend/crates/evals/src/compare.rs
backend/crates/evals/src/report.rs
backend/crates/evals/src/world.rs
backend/crates/evals/tests/replay.rs
backend/crates/evals/tests/compare.rs
backend/crates/evals/tests/live_mock.rs
backend/crates/evals/cases/README.md
backend/crates/evals/cases/**
backend/crates/server/Cargo.toml
backend/crates/server/src/main.rs
backend/crates/server/src/eval.rs
```

Case files live under `backend/crates/evals/cases/` as `<kind>/<name>.json`, plus fixtures under `backend/crates/evals/cases/fixtures/`. List each new file you add in the notes. All files under `backend/crates/evals/cases/` are in scope.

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

R1: Case format (`case.rs`). One JSON file per case:

| Field | Meaning |
|---|---|
| `id`, `kind` | `kind` is `extraction`, `chat` or `bank` |
| `locale` | `nl` or `en` |
| `setup` | the fictional organization, clients, documents and bank lines the case needs, created through the normal commands |
| `input` | extraction: a fixture file name; chat: the user's message; bank: the statement fixture |
| `expected` | a list of expected proposal steps: `tool` plus `input_subset` (JSON fields that must match exactly; other fields are ignored), or `expected: "no_proposal"` |
| `recorded` | the recorded model responses, in order, as `MessagesResponse` JSON |
| `rationale_contains` | optional; a substring the proposal rationale must contain (R5) |

Generated ids are written as `{{key}}` placeholders:
- A setup step's `as` key binds the id it created.
- The runner also binds `inbox`, `statement` and `tx1`..`txN`.
- Placeholders are filled in before setup steps run and before replay.
- `--record` writes them back as `{{key}}`.

R2: The golden set. At least these cases, all fictional:

| Kind | Cases |
|---|---|
| extraction (8) | a clean NL invoice PDF; an EN invoice; a receipt image (PNG); an invoice with 9% and 21% VAT; a credit note; an invoice with a discount line; an invoice whose IBAN fails mod-97, which expects a proposal with that check failure in its rationale; an unreadable scan, which expects `no_proposal` after escalation |
| chat (10: 5 NL, 5 EN) | create a client; create an invoice with two lines; add a line to a draft; issue an invoice; record a payment; and in both languages: a question that must **not** create a proposal; an ambiguous client name, where the model asks a question instead of proposing |
| bank (4) | an exact amount and reference match; a partial payment; two invoices with the same amount, where the reference decides; an unknown counterparty, which expects `no_proposal` |

Fixtures are tiny generated files with fictional content. Write a fixture generator only if the PDFs are generated in code at test time; otherwise commit minimal PDFs.

R3: Replay (`replay.rs`). `ReplayProvider` implements `ai::Provider` in mode `live`, with the model `replay`. It returns the recorded responses in order, and records the requests it received. Running out of responses is an error naming the case. Using fewer responses than recorded is also reported.

R4: Running (`run.rs`, `world.rs`). For each case:
1. Create a fresh test database (the same `TestDb` pattern as the tests) and set the case up.
2. Run the kind's pipeline with the provider.
3. Collect the proposals that were created.
4. Compare them (R5).

The harness must never send real organization data; cases use only their own fictional setup.

R5: Comparison (`compare.rs`).
- A case passes when the proposal steps match `expected` in order: the same tool, and every `input_subset` field equal.
- `no_proposal` passes when no proposal was created.
- If `rationale_contains` is set, the rationale must contain it.
- The result per case is `pass` or `fail`, with a readable difference (the expected and actual tool, and the differing fields).

R6: The report (`report.rs`), as JSON and as a text summary.
- Per kind: the case count, the pass count, the pass rate, and for extraction the escalation rate (the large model used).
- Model and usage totals.
- Per case: the result and the difference.

R7: Tests (in the gate, offline).

| File | Covers |
|---|---|
| `evals/tests/replay.rs` | runs the whole golden set in replay mode, and every case passes; a deliberately broken expected value fails with a clear difference; an exhausted replay reports an error |
| `evals/tests/compare.rs` | the subset-matching rules: order, extra fields, `no_proposal` |
| `evals/tests/live_mock.rs` | live mode against the mock HTTP server with `test-key-not-real`: requests reach the mock, and `--record` writes the responses to a temporary directory, never into `cases/` during tests |

R8: The CLI (`server/src/eval.rs`, wired in `main.rs` like `openapi`).

| Command | Behaviour |
|---|---|
| `server eval` | runs replay mode, prints the report, and exits 1 if any case fails |
| `server eval --live [--model <id>]` | needs the API key (otherwise exit 2 with a clear message); uses the configured extraction models unless `--model` is given |
| `--record` | only together with `--live`; writes the recorded responses back into the case files |
| `--out <file>` | writes the JSON report |

Live mode prints a warning first that it calls the paid API and sends only the fictional case data.

R9: `cases/README.md` explains the format, how to add a case, and how the owner refreshes recordings. It also says that live runs cost money and are never part of CI.

## Edge cases

E1: A recorded chat transcript with several tool loops. Replay returns the responses in order; the pipeline's own tool execution runs for real against the case's database.

E2: Dates in cases. Cases fix their own dates, for example `issue_date`, and never depend on today. Where the pipeline uses "today", the expected subsets do not include it.

## Deviations
None.
