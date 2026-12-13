# 049: One date type, one "today", one amount parser

## Overview
A code-health audit found core value types implemented several times, with rules that disagree:

- **Dates.** `pub type Date = (i32, u32, u32)` and `parse_date` live in the `numbering` crate. Six crates depend on numbering only to get dates. At least three crates validate dates on their own (`inbox/src/ubl_read.rs` `is_date`, `einvoice/src/writer.rs` `day_number`, `bank/src/camt_fields.rs` `day`), and `einvoice` accepts 2026-02-31.
- **Today.** The business day in Europe/Amsterdam is computed by four copies of the same SQL (`invoicing`, `numbering`, `payments`, `reminders`). The time zone is a literal in about 14 places. The AI prompt date uses `current_date` in the database session time zone, so around midnight it is off by a day; a drafted issue date then lands in the wrong year and VAT period. ROADMAP asks for "a single source for today's date".
- **Amounts.** Three decimal-to-cents parsers with different rules: `bank/src/camt_fields.rs` (unsigned, at most 2 decimals, capped), `einvoice/src/totals.rs` (signed, exactly 2 decimals, no overflow cap) and `inbox/src/ubl_read.rs` (signed, 0 to 2 decimals). The same UBL amount is read by different rules on export and import.
- **Locale formatting** of money and dates lives in the `pdf` crate; `mail` and `reminders` depend on the PDF renderer only for that.

Structural fix: one implementation of each, in `kernel` (pure) and `db` (the clock), and every copy deleted. Behaviour on valid input does not change; invalid dates that slipped through (`2026-02-31` in einvoice) are now refused.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name: never write the name of any other product in code, tests, commits or notes.

```lightjob-scope
backend/crates/ai/src/budget.rs
backend/crates/inbox/src/ubl_text.rs
backend/crates/inbox/tests/ubl_read_fields.rs
backend/crates/bank/src/camt.rs
backend/crates/bank/tests/camt.rs
backend/crates/einvoice/src/lines.rs
backend/crates/einvoice/tests/issue_date.rs
backend/crates/einvoice/tests/ubl_golden.rs
backend/crates/einvoice/tests/ubl_parts.rs
backend/crates/pdf/src/build.rs
backend/Cargo.lock
backend/crates/kernel/src/lib.rs
backend/crates/kernel/src/date.rs
backend/crates/kernel/src/date_tests.rs
backend/crates/kernel/src/money/mod.rs
backend/crates/kernel/src/money/cents.rs
backend/crates/kernel/src/money/cents_tests.rs
backend/crates/kernel/src/format.rs
backend/crates/kernel/src/format_tests.rs
backend/crates/kernel/tests/date.rs
backend/crates/kernel/tests/cents.rs
backend/crates/db/src/lib.rs
backend/crates/db/src/clock.rs
backend/crates/db/tests/clock.rs
backend/crates/numbering/Cargo.toml
backend/crates/numbering/src/lib.rs
backend/crates/numbering/src/date.rs
backend/crates/numbering/src/series.rs
backend/crates/numbering/src/allocate.rs
backend/crates/numbering/src/template.rs
backend/crates/ai/src/agent.rs
backend/crates/api/src/routes/ai.rs
backend/crates/auth/src/account_mail.rs
backend/crates/bank/Cargo.toml
backend/crates/bank/src/camt_fields.rs
backend/crates/bank/src/matching.rs
backend/crates/einvoice/Cargo.toml
backend/crates/einvoice/src/lib.rs
backend/crates/einvoice/src/totals.rs
backend/crates/einvoice/src/writer.rs
backend/crates/importer/Cargo.toml
backend/crates/importer/src/counters.rs
backend/crates/importer/src/documents.rs
backend/crates/inbox/Cargo.toml
backend/crates/inbox/src/record.rs
backend/crates/inbox/src/ubl_read.rs
backend/crates/invoicing/Cargo.toml
backend/crates/invoicing/src/rules.rs
backend/crates/mail/Cargo.toml
backend/crates/mail/src/query.rs
backend/crates/mail/src/templates.rs
backend/crates/payments/Cargo.toml
backend/crates/payments/src/commands.rs
backend/crates/payments/src/query.rs
backend/crates/payments/src/status.rs
backend/crates/payments/src/validate.rs
backend/crates/pdf/src/format.rs
backend/crates/pdf/src/lib.rs
backend/crates/proposals/src/autonomy.rs
backend/crates/proposals/src/metrics.rs
backend/crates/proposals/src/policy.rs
backend/crates/reminders/Cargo.toml
backend/crates/reminders/src/query.rs
backend/crates/reminders/src/schedule.rs
backend/crates/reminders/src/send.rs
backend/crates/reminders/src/templates.rs
backend/crates/rompslomp/Cargo.toml
backend/crates/rompslomp/src/xlsx_map.rs
backend/crates/server/src/reminders.rs
backend/crates/ai/tests/business_day.rs
backend/crates/payments/tests/payments_status.rs
backend/crates/pdf/tests/layout_text.rs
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

R1: `kernel::date::Date`.
- A newtype with private year, month and day, built only through `Date::parse("YYYY-MM-DD")` (the current `parse_date` rules, years 2000 to 2999) and `Date::from_ymd(y, m, d) -> Option<Date>`. Accessors, `Ord`, `Display` as `YYYY-MM-DD`, `day_number()` (days since 1970-01-01, the current `days_from_civil`), `add_days`, and `days_until`.
- `kernel::date::BUSINESS_TZ = "Europe/Amsterdam"`, the only literal of that zone in non-test Rust code.
- `numbering/src/date.rs` is deleted. Every crate that used `numbering::{Date, parse_date}` uses `kernel::date`. Remove the `numbering` dependency from crates that only needed it for dates.
- The three local validators (`is_date`, `day_number`, `day`) are deleted and replaced by `Date`.

R2: `db::clock::today(conn) -> AppResult<Date>`.
- One SQL expression using `BUSINESS_TZ`: the date of `now()` in that zone.
- The four copies of "today" call it. Every other SQL that needs the business day or converts a timestamp to a business date builds its text from `BUSINESS_TZ` (a `const` string or a small builder), never a literal.
- The AI prompt date (`ai/src/agent.rs`) uses `db::clock::today`.

R3: `kernel::money::Cents`.
- `Cents::parse(text, Fraction, Sign) -> Option<i64>` with `Fraction::{Exactly2, UpTo2}` and `Sign::{Signed, Unsigned}`, checked arithmetic, and an optional maximum.
- `bank` (CAMT), `einvoice` (UBL export reading back) and `inbox` (UBL import) use it with the options that match their format's rules today. For UBL, both export and import use the **same** options.
- Payments' `parse_cents` becomes a thin call to it with the payments rules (signed, up to 2 decimals, non-zero, the business maximum), or is replaced by it.
- One cents-to-text function (`Money::to_plain_string` or `Cents::to_plain`) replaces `einvoice::totals::amount`.

R4: `kernel::format`.
- The locale formatting of money and dates now in `pdf/src/format.rs` moves to `kernel::format`. `pdf`, `mail` and `reminders` use it; `mail` and `reminders` no longer depend on `pdf` for formatting (they may still depend on it to render PDFs).

R5: Tests.
- `kernel/tests/date.rs`: E1, E2.
- `kernel/tests/cents.rs`: E3.
- `db/tests/clock.rs`: E4.
- `ai/tests/business_day.rs`: E5.
- Every existing test keeps passing; tests may keep `Europe/Amsterdam` literals in their own SQL.

R9 (v2): Decisions.
- `ai/src/budget.rs` builds its business-day SQL with the `db::clock` builders; the zone literal lives only in `kernel::date::BUSINESS_TZ`.
- `is_date` and `cents` are deleted from `inbox/src/ubl_text.rs`; inbox reads through `Date::parse` and `Cents::parse`. Inbox dates follow the kernel rule (years 2000 to 2999). `ubl_read_fields.rs` asserts amounts and dates through the kernel functions.
- UBL amounts use the same options for export and import: 0 to 2 decimals, signed. A dot must be followed by 1 or 2 digits, so "12." is refused everywhere.
- No wrappers remain: `bank/src/camt.rs` and `einvoice/src/lines.rs` call the kernel parsers directly, and the old helpers in `camt_fields.rs` and `totals.rs` are deleted. Only the CAMT time-part split stays in bank.
- E1 and the 2026-02-31 refusal are tested in `kernel/tests/date.rs`; E2 is tested in `einvoice/tests/issue_date.rs`. The writer refuses an invalid issue date also without a due date.
- Locale formatting moves to `kernel::format` as pure functions. `pdf/src/build.rs` imports it from kernel directly; `pdf/src/format.rs` keeps only what is specific to the PDF renderer (its `inconsistent` error), and kernel contains no PDF-specific names. No re-export shim. reminders drops its pdf and numbering dependencies; mail keeps pdf because it renders PDFs.
- `Date::from_ymd` checks month and day against the calendar for any year; `Date::parse` adds the 2000 to 2999 rule. The year limits and `invalid_date` move to `kernel::date`.
- `db::clock` offers `business_date(timestamp_sql)`, `business_start(date_sql)` and `today(conn)`. API descriptions name the zone through `BUSINESS_TZ`. SQL inside `#[cfg(test)]` fixtures may keep its literal.

## Edge cases

E1: Calendar. `2024-02-29` parses, `2026-02-29` and `2026-02-31` do not, `1999-12-31` and `3000-01-01` do not. `day_number` of `1970-01-01` is 0, of `2000-03-01` is 11017. `add_days(-1)` of `2026-03-01` is `2026-02-28`.

E2: Einvoice. A UBL document with an issue date of `2026-02-31` is now refused by the writer's input check instead of being written.

E3: Amounts. With `Exactly2, Signed`: `-12.50` is -1250, `12.5` is refused. With `UpTo2, Unsigned`: `7` is 700, `-1` is refused. A value with 30 digits is refused, never a panic.

E4: Clock. With the database session time zone set to UTC at 23:30 UTC on 2026-12-31, `today` returns `2027-01-01` (use `SET LOCAL timezone` and a fixed `now()` through a transaction-scoped setting or by comparing against the same SQL expression; do not sleep).

E5: AI date. The system prompt of a turn contains the date that `db::clock::today` returns, also when the session time zone is UTC near midnight.

## Deviations
None.
