# 065: A professional PDF for quotes, invoices and credit notes

## Overview
The PDF of a document looks bare today: a plain title, the seller block, a table with thin lines and a long payment sentence. The owner approved a new design, in two HTML mocks:
- `design/pdf-offerte.html` (quote);
- `design/pdf-factuur.html` (invoice).

Both are A4 pages with the same structure:
- **Brand header**: a thin accent bar along the top edge, the logo (or the company name as a wordmark) on the left, and the sender's contact details small and right-aligned.
- **Address and details row**: on the left the buyer's address, placed for a window envelope, with a small return line above it. On the right, the document kind word in large type, with the details below it (number, dates, reference).
- **Opening**: the title and opening text from spec 064.
- **Lines table**: a position number, the description in bold with details in grey below it, quantity with unit, price, VAT and amount. Thin rules separate the rows. Optional quote lines go in their own section.
- **Bottom row**: the totals on the right, with the total in the accent colour. Beside them on the left: the validity (quote) or the payment details (invoice).
- **Quote acceptance row**: a signature box.
- **Footer** on every page: Chamber of Commerce number, VAT number, IBAN, BIC, and "Pagina x van y".

This job rebuilds the layout of the `pdf` crate to that design. It also adds a branding input (accent colour and logo), so that a later job can supply the organization's own branding. Until then, every caller passes the default branding: no logo, no accent colour.

Not in this job:
- storing an organization logo or accent colour, and any upload or settings UI (a later job);
- QR codes and online payment or acceptance links (no client portal yet);
- the client choosing another tier online;
- the web UI;
- the UBL e-invoice;
- other fonts: Helvetica and WinAnsi text stay as they are.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines; split modules where needed.
- No comments.
- No `unwrap`, `expect` or `panic` outside tests, and no `#[allow]`.
- No product name in code, tests, commits or notes.
- Fictional test data only. The only IBANs allowed are test IBANs, for example DE89 3704 0044 0532 0130 00.
- Every new user-facing text gets nl and en labels in `labels.rs`.

```lightjob-scope
backend/crates/pdf/**
backend/crates/api/src/routes/pdf.rs
backend/crates/api/tests/**
backend/crates/mail/**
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

R1: Branding input. Add to the `pdf` crate:
- `pub struct Branding { pub accent: Option<Rgb>, pub logo: Option<Logo> }`, with `Default` giving no accent and no logo;
- `pub struct Logo { pub width: u32, pub height: u32, pub rgb: Vec<u8> }`, holding raw 8-bit RGB pixels, row by row.

`document_pdf` takes `branding: &Branding` as a new parameter, after `theme`. The callers in `api/src/routes/pdf.rs` and `mail/src/send.rs` pass `&Branding::default()`. Nothing else in those callers changes.

The brand colour is `branding.accent`, or `theme.colors.text` when there is none. So a PDF without branding uses no colour at all.

A logo is used only when `width` and `height` are both above 0 and `rgb.len() == width * height * 3`. Any other logo is ignored, without an error: the PDF then shows the wordmark.

R2: Brand header, on page 1.
- **Accent bar**: a filled rectangle in the brand colour, 3 pt high, along the full width of the top edge of the page.
- **Logo**: top-left, at the top margin. It is scaled to fit inside 150 × 34 pt, keeping its aspect ratio, and embedded once as an image XObject (DeviceRGB, 8 bits per component).
- **Wordmark**: shown instead when there is no usable logo. It is the seller's legal name in bold, 14 pt.
- **Sender details**: top-right and right-aligned, 8 pt.
  - The legal name in bold, in the text colour.
  - Then street, postal code with city, phone and email, each on its own line and each only when present, in the grey of `theme.colors.accent`.
  - The website, when present, goes on the line after the email.

R3: Address and details row, below the header, on page 1.
- **Left column**, at most 255 pt wide:
  - first a return line, 6.5 pt in grey, "legal name · street · postal code city", with a thin rule below it;
  - then the buyer block: name in bold, the address lines, and the buyer's VAT number (as today) in grey.
- **Window envelope**: the top of the buyer name sits between 127 pt and 142 pt from the top edge of the page (45–50 mm).
- **Right column**:
  - the document kind word ("Offerte", "Factuur", "Creditnota" and their en texts) in bold, 22 pt;
  - below it, the details as two aligned columns, label in grey on the left and value on the right, 8.5 pt.
- **Detail rows**, in this order, each only when present:
  1. **number**, with the label "Offertenummer", "Factuurnummer" or "Creditnotanummer";
  2. **issue date**, with the existing date label;
  3. **due date**;
  4. **valid until**;
  5. **reference**;
  6. **credit reference**, the existing row for a credit note.
- **Number**: it is no longer drawn under the title. A draft has no number row.
- **Draft mark**: drafts still show it, below the kind word.

R4: Opening. The subject and intro (spec 064) stay where they are: full width, between the address row and the table. Nothing changes for them except the spacing.

R5: Lines table. The columns are:
- position number (`1`, `2`, …), counting only the non-optional lines;
- description;
- quantity with unit, as one cell, for example "1.000 vel";
- price;
- VAT;
- amount.

The quantity, price, VAT and amount columns are right-aligned. The description takes all remaining width.

**Header**: 7.5 pt, uppercase, in grey, with a 1.2 pt rule in the text colour below it.

**Rows**:
- The first line of the description is in bold. The details and the period (today joined into the description) follow below it on their own lines, in grey, at 8 pt.
- Between rows there is a 0.5 pt rule in a light grey, `theme.colors.line`, a new theme colour.

**Model changes**: `LineRow` gets `position: Option<String>`, `title: String` and `details: Vec<String>`, in place of `description`. Quantity and unit become one field, `quantity`. `marker` is removed.

**Price**: shown with the decimals the line needs. At least 2 and at most 4, with trailing zeros beyond 2 dropped. So `0.135` shows as "€ 0,135" (en "€0.135"), and `85.00` stays "€ 85,00". Amounts and totals keep 2 decimals.

On a new page, the table header repeats, as today.

R6: Optional quote lines.
- They no longer sit between the other lines.
- After the last normal line comes a section row, 7.5 pt, uppercase, in grey. The text is new: "Optioneel · niet in het totaal" (nl) / "Optional · not included in the total" (en).
- Below it come the optional lines, in the regular style but in grey. Their amount is shown without parentheses, and they have no position number.

R7: Totals, at the right of the bottom row, in a block 220 pt wide.
- **Rows**: subtotal, discount, the VAT rows per rate with their basis, and the total, as today.
- **Total**: a 1.2 pt rule above it. The row is bold at 12 pt, with the amount in the brand colour.
- **Quote with optional lines**: the existing optional total follows, at 8 pt in grey.
- **Invoice with credits or payments**: rows follow the total when the invoice has a known open amount (`open_total`) that differs from `totals.payable`:
  - "Gecrediteerd" / "Credited": minus `credited_total`, when that is above 0;
  - "Al betaald" / "Already paid": minus the rest, when that is above 0. The rest is `totals.payable − credited_total − open_total`.
  - "Te betalen" / "Amount due": `open_total`, bold at 12 pt, in the brand colour.

  These rows appear only together: either all that apply, or none.
- **Source totals**: a document with `source_totals` keeps showing them as today.

R8: Left of the totals, in the bottom row, at most 230 pt wide.
- **Invoice**: a heading "Betalen" / "Payment", 7.5 pt, uppercase, in grey. Below it, label and value rows at 8.5 pt, each only when present:
  - "Bedrag" / "Amount": the amount due (open amount, else the payable total);
  - "Vóór" / "Due by": the due date;
  - "IBAN": grouped in blocks of 4;
  - "T.n.v." / "Account name": the legal name;
  - "Kenmerk" / "Reference": the number.

  This replaces the long payment sentence.
- **Credit note**: the same heading, with the existing credit note payment text as its body.
- **Quote**: a heading "Voorwaarden" / "Terms", with "Geldig tot en met {date}" / "Valid until {date}" when there is a valid-until date.
- **Document notes** (`notes`): they follow in the same left column, wrapped, at 8.5 pt.

The bottom row starts below the table. When it does not fit on the current page, it moves to a new page as a whole. Left and right never overlap.

R9: Quote acceptance. A quote gets an acceptance box below the bottom row:
- a light-grey rounded border, `theme.colors.line`;
- the heading "Akkoord" / "Acceptance";
- the text "Voor akkoord: naam, datum en handtekening" / "For acceptance: name, date and signature";
- two signature lines, side by side, with the small labels "Naam en datum" / "Name and date" and "Handtekening" / "Signature".

Invoices and credit notes have no such box.

R10: Footer, on every page.
- **Left**: a single line, 7 pt, in grey, with the items joined by " · ":
  - "KvK {number}" / "CoC {number}";
  - "Btw {number}" / "VAT {number}";
  - "IBAN {grouped}";
  - "BIC {code}".

  Each item appears only when present. Email, phone and website are no longer in the footer (they are in the header).
- **Right**: "Pagina x van y" / "Page x of y".
- **Rule**: a 0.5 pt rule in `theme.colors.line` above the footer.

R11: Following pages. Page 2 and later get the accent bar too.

On the top right, small, they show:
- the kind word and number, for example "Factuur F-2026-0012";
- for a draft, the kind word only.

The address row and the opening appear on page 1 only.

R12: One page for the designs. Two fixtures in the pdf tests must each render to exactly one A4 page:
- **Quote**: the data of `design/pdf-offerte.html`. That is 5 lines and 1 optional line, a subject and an intro, and a valid-until date.
- **Invoice**: the data of `design/pdf-factuur.html`. That is 10 lines, a subject and an intro, a due date, a reference, and a partly paid open amount.

A third fixture with 40 lines renders to more pages. It must satisfy four checks:
- the table header repeats;
- every page has the footer with the right "Pagina x van y";
- the bottom row is never split across two pages;
- nothing overlaps.

R13: Theme. All new sizes, colours and spacings live in `theme.rs`, as the existing test `style_literals_live_only_in_the_theme` requires. `theme.colors.line` is a light grey (about 0.88). The default theme reflects the new layout, and its test is updated.

R14: Existing tests. The existing pdf tests (`backend/crates/pdf/tests/model.rs`, `backend/crates/pdf/tests/render.rs`, the layout tests and their support files) may change to the new model and layout. Among them are the tests that compare `document_pdf` output or `LineRow` values to literals. The callers' tests in `api` and `mail` may change only for the new `document_pdf` parameter and the new PDF text.

## Edge cases
E1: a `Logo` with `rgb.len()` that does not match `width * height * 3` gives the wordmark, and no error.
E2: a logo of 1200 × 300 px is drawn at 136 × 34 pt; a logo of 300 × 300 px at 34 × 34 pt.
E3: with `Branding::default()`:
  - the accent bar and the total amount are in the text colour;
  - the PDF contains no image XObject.
E4: an invoice without an IBAN shows the "Betalen" heading with amount, due date and reference, and no IBAN or account-name rows.
E5: an English invoice uses the en texts throughout, including "Page 1 of 1".
E6: an invoice paid in full:
  - shows "Al betaald" for the full amount and "Te betalen € 0,00";
  - its "Bedrag" row shows € 0,00.
E7: a credit note shows "Creditnota" with its number and its credit reference row, and its total.
E8: text extraction (lopdf) of the quote fixture gives, in order:
  1. the wordmark;
  2. "Offerte";
  3. the number;
  4. the subject;
  5. the first line title;
  6. "Optioneel";
  7. "Totaal";
  8. "Akkoord";
  9. "Pagina 1 van 1".
E9: a line price of `0.1350` shows "€ 0,135". A price of `12.5000` shows "€ 12,50".

## Deviations
Record in `notes.md` any requirement you could not meet exactly, and why. Ask a question before you change anything outside the scope.
