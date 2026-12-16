# 064: A quote or invoice has a title and an opening text for the client, also on the PDF

## Overview
The owner's design (`design/body.html`, tab "Deze offerte / Deze factuur" above the lines; `design/document.html`) gives every quote and invoice two texts for the client:
- **Titel**: one line, for example "Huisstijl en drukwerk najaar 2026";
- **Omschrijving voor de klant**: a short opening text of one or more lines.

Both appear at the top of the document, above the lines. The owner wants them on the PDF too.

Today a document header has `notes` (shown at the bottom of the PDF) and `buyer_reference`, but no title and no opening text.

Structural fix:
- two new header fields, `subject` and `intro`, stored on the document;
- edited with the existing header commands, while the document is a draft;
- frozen once issued, like the rest of the header;
- rendered on the PDF between the top blocks and the lines table.

The internal name is `subject`, because `PdfModel.title` already means the document kind word ("Factuur", "Offerte").

Not in this job:
- any web UI (the design mock already shows it);
- the UBL e-invoice (no field for it there);
- importers, the inbox and AI quote drafting: they keep setting neither field, so they write `None`;
- a per-document contact person (t.a.v.).

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No comments.
- No `unwrap`, `expect` or `panic` outside tests, and no `#[allow]`.
- No product name in code, tests, commits or notes.
- Fictional test data only.
- Every new user-facing code gets nl and en texts.

```lightjob-scope
backend/migrations/**
backend/crates/documents/**
backend/crates/invoicing/**
backend/crates/pdf/**
backend/crates/api/**
backend/crates/tools/**
backend/crates/ai/src/quote_draft.rs
backend/crates/importer/**
backend/crates/mail/tests/**
backend/crates/peppol/tests/**
backend/crates/reminders/tests/**
backend/crates/einvoice/tests/support/ubl_documents.rs
contract/openapi.json
packages/api-client/**
packages/i18n/src/messages/**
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

R1: Columns. A new migration adds two columns to `documents`:
- `subject text NULL`, with a check `char_length(subject) <= 200`;
- `intro text NULL`, with a check `char_length(intro) <= 4000`.

Existing rows keep NULL. Nothing else in the table changes.

R2: Header input. `HeaderInput` gets `subject: Option<String>` and `intro: Option<String>`, both `#[serde(default)]`, so existing API clients that omit them keep working.

Validation follows `buyer_reference`:
- trim, and store an empty or whitespace-only value as `None`;
- over the limit is refused with the existing `INVALID_LENGTH`, on field `subject` or `intro`;
- `intro` keeps its inner line breaks;
- `subject` is one line: a line break in it is refused with a new code `subject_single_line`, with nl and en texts.

R3: Commands. `CreateDocument` and `UpdateHeader` store both fields. `UpdateHeader` on a document that is no longer a draft is refused with the existing `not_editable`, as today. The audit log's normalized header (`normalized_header`) includes both values.

R4: Reads. `Document` (from `load_document` / `get_document`) has `subject` and `intro`. The document list does not get them. The OpenAPI contract and the generated api-client are regenerated.

R5: Frozen once issued. An issued invoice or a sent quote keeps the `subject` and `intro` it had at issue. The existing immutability guard (the one that keeps the header of an issued document from changing) covers both columns. A test proves that an update after issue is refused and the values are unchanged.

R6: Derived documents.
- Converting a quote into an invoice copies `subject` and `intro` into the new draft invoice.
- A credit note and a duplicate copy `subject` only, and leave `intro` empty.
Wherever the code builds the new header (`relation.rs`, `source.rs` or the invoicing conversion), these fields are set explicitly. A test covers each case.

R7: PDF. `PdfModel` gets `subject: Option<String>` and `intro: Option<String>`. `build.rs` fills them from the document, as `None` when empty.

The layout draws them once, on the first page:
- below the top blocks (seller, buyer, title, meta), before the lines table;
- across the full content width;
- `subject` in the bold body style, one size above the body text;
- `intro` below it in the regular body style, wrapped to the width, keeping the line breaks;
- a gap of `spacing.block` above the lines table.

When both are empty, the page looks exactly as today. A layout test proves that the table's top position is unchanged in that case.

Long `intro` text that does not fit the first page wraps on as the lines table does. It must never overlap the table.

R8: Tools. The AI tool descriptions for the header commands in `tools/src/registry.rs` mention the two new fields in the style of the existing ones. The tool input schema follows from `HeaderInput`.

## Edge cases
E1: `subject` of exactly 200 characters is stored; 201 is refused on field `subject`.
E2: `intro` "  Regel één\nRegel twee  " is stored as "Regel één\nRegel twee", and the PDF shows it on two lines.
E3: Setting `subject` to an empty string on a draft clears it (stored as `None`).
E4: A document in another tenant stays invisible (the existing RLS tests keep passing).
E5: A PDF of a draft shows the subject and intro too (drafts already render with the draft mark).

## Deviations
