# 015b: PDF Documents (Invoice, Credit Note, Quote) with a Swappable Layout Theme

## Overview
Every document can be downloaded as a **PDF**: invoices, credit notes and quotes, including drafts. A draft carries a clear **CONCEPT** / **DRAFT** mark. The PDF is in the document's own language, nl or en (008f/010b).

**Owner decision (2026-12-10).** The owner has their own design preferences. This job builds the **engine** with a sober, neutral **default layout**. Everything visual lives in one `PdfTheme` value:
- fonts and sizes;
- colours;
- margins and spacing;
- column widths;
- line thickness;
- which blocks appear where.

The engine has no hard-coded styling. A later design job only adds a theme. No logo yet: the organization profile has no logo field.

**Pipeline**
- `document → PdfModel`: a pure content model. All texts are already localized and formatted.
- `PdfModel + PdfTheme → layout`: a pure step that places boxes, with page breaks.
- `layout → PDF bytes`.

Each step is testable on its own. The output is **deterministic**: there is no clock, and the same input gives the same bytes.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name.
- Fictional test data only.
- No IBAN literal in any file.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/crates/pdf/Cargo.toml
backend/crates/pdf/src/lib.rs
backend/crates/pdf/src/model.rs
backend/crates/pdf/src/build.rs
backend/crates/pdf/src/labels.rs
backend/crates/pdf/src/format.rs
backend/crates/pdf/src/theme.rs
backend/crates/pdf/src/layout.rs
backend/crates/pdf/src/table.rs
backend/crates/pdf/src/render.rs
backend/crates/pdf/src/text.rs
backend/crates/pdf/tests/model.rs
backend/crates/pdf/tests/layout.rs
backend/crates/pdf/tests/render.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/pdf.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/contract.rs
backend/crates/api/tests/pdf_http.rs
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

R1: Dependencies.

**PDF writer**
- Add **one** PDF-writing crate at its current major version as a workspace dependency, either `printpdf` or `pdf-writer`.
- Use the **standard PDF base fonts** (Helvetica family) with **WinAnsi** encoding. No font file is vendored or downloaded.
- Text must stay extractable.

**Text extraction in tests**
- Add one text-extraction crate as a **dev-dependency**, for example `lopdf` or `pdf-extract`, so tests can read the text back.
- If the chosen writer cannot produce WinAnsi text that `€`, `é`, `ë` and `ü` survive in extraction, ask before choosing another approach.

R2: Content model (`model.rs`, `build.rs`).

`build(document, parties, locale) -> PdfModel` is a pure function.

**Parties.** For issued, sent, accepted, declined and imported documents, the parties come from the document's seller and buyer snapshots. For drafts, they are a preview built from the current organization profile and the client, using the existing `invoicing` snapshot helpers. The route loads both.

**`PdfModel`**

| Field | Content |
|---|---|
| `title` | Factuur / Invoice, Creditnota / Credit note, Offerte / Quote |
| `draft_mark` | `CONCEPT` / `DRAFT`, only for drafts |
| `number` | the number, or none for a draft |
| `meta` | the date rows below |
| `seller_block` | the seller's name and address lines |
| `buyer_block` | the buyer's name, address lines and VAT number when present |
| `lines` | the line rows below |
| `totals` | the total rows below |
| `vat_notes` | the VAT notes below |
| `payment` | the payment text below |
| `notes` | the document notes |
| `footer` | KvK, VAT number, IBAN, BIC, email, phone and website, as present |

**Meta rows**
- Date rows: invoice date, due date and valid-until, as they apply.
- Your reference, from `buyer_reference`.
- For credit notes: "Creditnota voor factuur F-2026-0001 van 2 maart 2026" (from `related`, with its issue date).

**Line rows**
- Item lines carry: description, quantity, unit label, unit price, VAT %, and amount.
- Discount lines are shown as negative amounts.
- Optional lines on quotes are marked `Optioneel` / `Optional`, and their amount is shown as not included in the total.
- Tiered lines show the effective price.
- Multi-line descriptions keep their line breaks.

**Total rows**
- Subtotal.
- Document discount with its percentage, when present.
- One row per VAT rate: basis and VAT.
- Total.
- For quotes with optional lines: an extra row with the total of the optional lines.
- For **imported** documents with `source_totals`: the source totals are shown as the authoritative totals (014e3).

**VAT notes**
- Legally required texts per category used:
  - `AE`: "Btw verlegd" / "VAT reverse charged";
  - `K`: "Intracommunautaire levering, btw verlegd" / "Intra-Community supply";
  - `G`: "Export buiten de EU" / "Export outside the EU";
  - `E` / `O`: "Vrijgesteld van btw" / "Exempt from VAT".
- When the buyer has a VAT number, it is shown with the reverse-charge note.

**Payment**
- Invoices: "Gelieve € 1.234,56 vóór 1 april 2026 over te maken op IBAN … t.n.v. … o.v.v. F-2026-0001" (the en equivalent in English). It uses the open total when credit notes exist (014d `open_total`).
- Credit notes: "Het bedrag wordt verrekend of teruggestort." / "The amount will be settled or refunded."
- Quotes: "Geldig tot …" / "Valid until …".

R3: Labels and formatting (`labels.rs`, `format.rs`).
- Every fixed text is in a static nl/en table, like `einvoice/src/codes.rs` (015a).
- Units have nl/en labels, for all 13 units (012b).
- **Money:**
  - nl: `€ 1.234,56`, with a negative written `-€ 1.234,56`;
  - en: `€1,234.56`.
- **Dates:**
  - nl: `2 maart 2026`;
  - en: `2 March 2026`.
- **Quantities:**
  - trailing zeros are trimmed (`2`, `2,5`);
  - nl uses a decimal comma, en a decimal point.
- **Percentages:**
  - nl: `21%`, `5,5%`;
  - en: `21%`, `5.5%`.

R4: Theme (`theme.rs`).
- `PdfTheme` holds every visual parameter: page size (A4), margins, font family per role (regular and bold), sizes per role, colours as RGB, column definitions for the line table (relative widths and alignment), rule thickness, spacing, and the order of the top blocks.
- `PdfTheme::default()` is the sober layout:
  - black text on white;
  - one accent grey;
  - seller top left;
  - title and meta top right;
  - buyer below the seller;
  - then the table, totals right-aligned, VAT notes, payment, notes, and the footer at the bottom of every page.
- The engine reads **only** the theme for visual choices. No style literal appears outside `theme.rs`, and a test enforces this for the colour and size constants.

R5: Layout (`layout.rs`, `table.rs`, `text.rs`).

`layout(model, theme) -> Vec<Page>` is pure, and places text runs and rules at absolute positions.

**Text**
- Text wraps by word using the base-font character widths, i.e. the standard AFM widths of Helvetica and Helvetica-Bold. A word longer than a column is broken.

**Page breaks**
- The table header repeats on every page.
- A line row never splits across pages.
- The totals block stays together. When it does not fit, it moves to the next page.
- Every page shows its footer and "Pagina 1 van 2" / "Page 1 of 2".

**Characters**
- Characters outside WinAnsi are replaced by their Unicode-decomposition base character when one exists in WinAnsi (`ł` → `l`), otherwise by `?`.
- `layout` reports whether any replacement happened.

R6: Render (`render.rs`).
- `render(pages, theme) -> Vec<u8>`.
- The document info is fixed: title "<title> <number>" and producer empty.
- No timestamps, so the output is deterministic.

The public entry point is `pdf::document_pdf(document, parties, locale, &PdfTheme) -> AppResult<PdfFile>`, where `PdfFile` is:

| Field | Meaning |
|---|---|
| `bytes` | the PDF |
| `file_name` | the file name |
| `text_substituted` | whether `layout` replaced any character |

R7: HTTP (`routes/pdf.rs`).

`GET /api/v1/documents/{id}/pdf`, gated by `DocumentsRead`.

**Success**
- 200 with `content-type: application/pdf`.
- `content-disposition: attachment; filename="<number>.pdf"`. Drafts are named `concept-<short id>.pdf` (nl) or `draft-<short id>.pdf` (en). Unsafe characters become `_`, as in 015a.
- `x-pdf-text-substituted: true` when it applies.

**Errors**
- An unknown document, or one from another tenant, returns 404.

**Contract**
- Regenerated, with 53 operations. The 200 response is documented as `application/pdf` binary.

R8: Tests.

**Model tests**
- Every R2 rule.
- Both locales.
- Every VAT note category.
- Credit-note reference.
- Optional quote lines.
- Imported source totals.
- Open total after a credit note.

**Format tests**
- Every R3 formatting case.

**Layout tests**
- Wrapping, including a long unbreakable word.
- A 120-line invoice spreads over several pages, with the header repeated and no split rows.
- The totals block moves whole to the next page.
- Page numbering.
- Character substitution.

**Render tests**
- Extracted text contains the expected strings in order: title, number, buyer name, a line description, the total with `€` and the payment sentence.
- Identical input gives identical bytes.

**Theme test**
- Changing the theme's accent colour changes the output bytes.
- Changing nothing does not.

## Edge cases

E1: A Dutch invoice. A fictional issued nl invoice with 2 lines at 21% and 1 at 9% shows the following in its extracted text:
- `Factuur`;
- `F-2026-0001`;
- `2 maart 2026`;
- `€ 1.234,56`, in the format of its total;
- `Btw 21%`;
- `Gelieve`;
- the buyer's name.

E2: An English invoice for an English client shows `Invoice`, `2 March 2026`, `Payment of €…` and English unit labels.

E3: Draft. A draft quote shows `CONCEPT` and has no number. Its filename is `concept-<id8>.pdf`. Its seller block comes from the current organization profile.

E4: Reverse charge. An `AE` line produces "Btw verlegd" and the buyer's VAT number.

E5: Credit note. A credit note shows "Creditnota voor factuur F-2026-0001 van 2 maart 2026". Its lines and totals are shown as stored, so the quantities, amounts and total are negative (for example `-€ 121,00`), and it carries the settlement text.

E6: Long invoice. 120 lines produce more than one page. Each page has the table header and "Pagina x van y", and no row is split.

E7: Substitution. A buyer name containing `ł` renders as `l`, and `text_substituted` is true.

E8: HTTP.
- 200 with `application/pdf`, a body that starts with `%PDF-`, and the filename.
- Another tenant's document returns 404.
- A user without `DocumentsRead` gets 403.

## Deviations
None.
