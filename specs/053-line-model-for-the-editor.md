# 053: Line model for the line editor

## Overview
The owner's design for the body of the invoice and quote screen (`design/body.html`) needs line data the backend does not have yet:

- **Details.** Each line has a free multi-line explanation under its description ("Toelichting"), shown to the client.
- **Date or period.** A line can carry one date or a period (start and end), with an optional label such as "Leverdatum".
- **Package prices.** Tiers can be prices per unit (today's behaviour) or a fixed price per package: "500 sheets for 95.00, 1000 sheets for 135.00". In package mode the line's quantity is one of the package quantities and the line net is that package's price.
- **Units.** The design uses "sheet" and "set", which the unit list lacks.
- **Client choices.** On a quote, the client chooses which optional lines to include and, for a line with package tiers, which package. The line's own quantity is the default choice. Converting a quote already takes the chosen optional lines; it does not take a chosen package.

Structural fix: the line model, its validation, totals, views, PDF, UBL, copies and conversion learn these fields once, in the documents and invoicing crates, and the contract carries them, so the line editor (a later job) only renders and edits them.

Not in this job: any UI, a public quote page for the client, and the label of a line date in UBL (UBL has no field for it; the label is shown on the PDF and in the app only).

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines. Move inline tests to a sibling `*_tests.rs` file where a file would otherwise pass the limit.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name in code, tests, commits or notes.
- Fictional test data only.
- Every new user-facing code is a `kernel::Code`, declared once, with `error.<code>` texts in both en and nl.
- Issued documents stay immutable; frozen totals (041) and fiscal retention (042) keep working unchanged for existing documents.

```lightjob-scope
backend/crates/documents/src/codes.rs
backend/crates/importer/src/batch.rs
backend/crates/documents/src/query.rs
backend/crates/documents/src/relation.rs
backend/crates/api/src/routes/issuing.rs
backend/crates/einvoice/src/writer.rs
backend/crates/einvoice/src/rules.rs
backend/crates/documents/tests/amount_limits.rs
backend/crates/documents/tests/documents.rs
backend/crates/documents/tests/extras.rs
backend/crates/documents/tests/immutability.rs
backend/crates/importer/tests/chronology_lock.rs
backend/crates/importer/tests/import_documents.rs
backend/crates/invoicing/tests/credit_vat.rs
backend/crates/invoicing/tests/events.rs
backend/crates/invoicing/tests/quote.rs
backend/crates/invoicing/tests/support/credit_world.rs
backend/crates/invoicing/tests/support/issue_world.rs
backend/crates/mail/tests/sender.rs
backend/crates/mail/tests/support/mod.rs
backend/crates/peppol/tests/send.rs
backend/crates/peppol/tests/sender.rs
backend/crates/reminders/tests/support/mod.rs
backend/crates/tools/tests/mail_tools.rs
backend/crates/tools/tests/peppol_tools.rs
backend/crates/tools/tests/reminder_tools.rs
backend/crates/einvoice/tests/support/ubl_documents.rs
backend/crates/pdf/tests/model.rs
backend/crates/pdf/tests/render.rs
backend/migrations/0056_line_model.sql
backend/crates/documents/src/model.rs
backend/crates/documents/src/lines.rs
backend/crates/documents/src/tiers.rs
backend/crates/documents/src/unit.rs
backend/crates/documents/src/validate.rs
backend/crates/documents/src/validate_tests.rs
backend/crates/documents/src/view.rs
backend/crates/documents/src/view_tests.rs
backend/crates/documents/src/extras.rs
backend/crates/documents/src/frozen.rs
backend/crates/documents/src/lib.rs
backend/crates/documents/tests/lines.rs
backend/crates/documents/tests/line_model.rs
backend/crates/invoicing/src/copy.rs
backend/crates/invoicing/src/convert.rs
backend/crates/invoicing/tests/convert.rs
backend/crates/einvoice/src/lines.rs
backend/crates/einvoice/src/codes.rs
backend/crates/einvoice/tests/line_model.rs
backend/crates/tools/tests/registry.rs
backend/crates/pdf/src/build.rs
backend/crates/pdf/src/labels.rs
backend/crates/pdf/tests/layout_text.rs
backend/crates/api/src/routes/documents.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/contract.rs
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
packages/api-client/src/generated/error-codes.ts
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

R1: Storage (migration 0056).
- `document_lines` gets `details text NULL` (1 to 4000 characters when present), `period_start date NULL`, `period_end date NULL`, `period_label text NULL` (1 to 60 characters when present) and `tier_mode text NOT NULL DEFAULT 'unit'` with the values `unit` and `package`.
- Checks: `period_end` needs `period_start` and is not before it; `period_label` needs `period_start`; a discount line is always in `unit` mode and has no period (it may have details).
- Existing rows keep their meaning: all existing lines are `unit` mode with no details and no period.
- The immutability guards of issued documents cover the new columns.

R2: Units.
- `Unit` gets `Sheet` and `Set`, with their UN/ECE recommendation 20 codes in einvoice (`ST` and `SET`), their PDF labels, and `unit.sheet` / `unit.set` texts (en `sheet`/`set`, nl `vel`/`set`).

R3: Input and validation (`LineInput`, `validate.rs`, `tiers.rs`).
- `LineInput` gets `details`, `period` (`{ start, end, label }`, each part optional as in R1) and `tier_mode` (`unit` or `package`, default `unit`). All new fields are optional in JSON, so existing callers keep working.
- Package mode: the line must have at least one tier; its quantity must equal one tier's `from_quantity`; that tier's `unit_price` is the package price. Otherwise field errors with new codes `package_quantity_not_a_tier` and `package_needs_tiers`.
- Unit mode keeps today's tier rules unchanged.
- Dates use `kernel::date::Date`; a bad date is `invalid_date`, an end before the start is `period_end_before_start`, a label without a start is `period_label_needs_date`.

R4: Amounts.
- Package mode: the line net is the package price, not quantity times price. The effective unit price shown is the package price divided by the quantity, rounded as unit prices are today, and is for display only; totals, VAT and frozen totals use the package price.
- `next_tier` in package mode is the next larger package, if any.
- Frozen totals and every total and VAT calculation give the same result for existing unit-mode lines as before.

R5: Views and contract.
- `DocumentLine` gets `details`, `period` and `tier_mode`. Regenerate the contract, the client types and the error-code list.

R6: Copies and conversion (`invoicing`).
- Copying a document and converting a quote copy the new fields.
- `ConvertQuote` gets `packages: Option<Vec<{ line_id, quantity }>>`: for each listed line, which must be a package-mode line of the quote, the chosen quantity, which must be one of its tier quantities. The invoice line takes that quantity and its package price. A line not listed keeps the quote's quantity. Unknown or invalid choices are refused with field errors on `packages` (`unknown_line`, existing, and `package_quantity_not_a_tier`).

R7: PDF and UBL.
- PDF: details print under the description as wrapped lines; the period prints as `<label> <date>` or `<label> <start> – <end>`, without label when there is none, dates formatted by `kernel::format` in the document locale; a package line prints its quantity, unit and package price.
- UBL: details go to the line `cbc:Note`; the period to the line `cac:InvoicePeriod` (`cbc:StartDate`, and `cbc:EndDate` when present; a single date is both start and end); a package line writes `cbc:PriceAmount` as the package price with `cbc:BaseQuantity` equal to the quantity, so `LineExtensionAmount` equals the package price.

R8: Texts (en / nl), next to the existing families.
- `package_quantity_not_a_tier`: `Choose one of the package quantities.` / `Kies een van de pakketaantallen.`
- `package_needs_tiers`: `A package price needs at least one package.` / `Een pakketprijs heeft minstens één pakket nodig.`
- `period_end_before_start`: `The end date is before the start date.` / `De einddatum ligt voor de begindatum.`
- `period_label_needs_date`: `A date label needs a date.` / `Een datumlabel heeft een datum nodig.`
- `unit.sheet`, `unit.set` as in R2.

R9: Tests.
- `documents/tests/line_model.rs` (new): E1 to E5.
- `invoicing/tests/convert.rs`: E6.
- `einvoice/tests/line_model.rs` (new): E7.
- `pdf/tests/layout_text.rs`: details, period and package line text.
- `api/tests/contract.rs`: the new fields are in the contract.

R10 (v2): Decisions.
- `LineInput` gets a typed constructor for a plain item line (description, quantity, unit, unit price, VAT), with every optional field absent. Production code and tests that build plain lines use it instead of repeating every field; tests keep their values.
- `ConvertBody` in `api/src/routes/issuing.rs` carries `packages`.
- The UBL writer emits `cbc:Note`, `cac:InvoicePeriod` and `cbc:BaseQuantity` from new optional fields on the UBL line.
- A discount line with a period is refused with a new code `period_not_allowed` on `period` (en `A discount line has no date.` / nl `Een kortingsregel heeft geen datum.`).
- All new codes are declared in `documents/src/codes.rs` next to the existing ones.
- `tier_mode` is a typed enum. In package mode the stored `unit_price` is the chosen package's price, so the stored line is consistent; the net uses the package matched on the absolute quantity, with the sign of the quantity.
- The PDF prints details and the period as extra lines of the description text.

## Edge cases

E1: Package line. Tiers 500 → 95.00, 1000 → 135.00, 2500 → 195.00; quantity 1000, unit sheet, VAT 21%: net 135.00, VAT 28.35, effective unit price 0.135, next tier 2500.

E2: Package quantity not a tier. The same line with quantity 1200 is refused with `package_quantity_not_a_tier` on `quantity`; package mode without tiers with `package_needs_tiers` on `tiers`.

E3: Unit mode unchanged. A unit-mode line with tiers gives exactly today's net, effective price and next tier, and an existing document's frozen totals are unchanged after the migration.

E4: Period rules. Start 2026-03-01 and end 2026-03-31 with label `Periode` is accepted; end 2026-02-28 is refused with `period_end_before_start`; a label without start with `period_label_needs_date`; start 2026-02-31 with `invalid_date`.

E5: Details and immutability. Details of 4000 characters are accepted, 4001 refused with `invalid_length`; after issuing, changing details or the period of a line is refused like any other change to an issued document.

E6: Convert with a package choice. A quote with the E1 line (quantity 1000) converted with `packages` `[{ line, 2500 }]` gives an invoice line with quantity 2500 and net 195.00; without `packages` the invoice keeps 1000 and 135.00; a choice of 1200 is refused with `package_quantity_not_a_tier`, a unit-mode line with `unknown_line`.

E7: UBL. The E1 line writes `cbc:Note` with the details, `cac:InvoicePeriod` with the period, `cbc:PriceAmount` 135.00 with `cbc:BaseQuantity unitCode="ST"` 1000, and `cbc:LineExtensionAmount` 135.00; the document stays valid against the existing UBL checks.

## Deviations
None.
