# 043: Uploads are parsed with bounded cost

## Overview
A security audit found two ways one uploaded file can take the service down for every tenant:

1. **XML with quadratic cost.** The UBL reader (`inbox/src/ubl_read.rs`) and the CAMT reader (`bank/src/camt.rs`) rebuild the full element path with `join("/")` on every start and end tag, and nesting depth is unbounded. A 10 MiB file of about 1.4 million nested elements costs on the order of 10^12 bytes of copying. Parsing runs synchronously on the async runtime, inside an open database transaction, so the request timeout cannot stop it. Reachable through inbox upload (`DocumentsWrite`), bank import, and Peppol inbound from any external sender.
2. **XLSX with unbounded memory.** The import reader (`rompslomp/src/xlsx.rs`) calls `worksheet_range_at`, which allocates a dense rows × columns grid before any limit is checked. Two cells at `A1` and `XFD1048576`, or a zip bomb, make the allocation fail. In Rust that aborts the whole process.

Structural fix:
- **One bounded XML path tracker** shared by every XML reader. It keeps the path incrementally, so each tag costs O(name length), and it refuses documents nested deeper than a fixed limit.
- **Bounded XLSX reading.** Check the archive's declared uncompressed sizes and entry count before parsing, and read cells with a streaming reader that enforces a maximum row and column, never a dense range.
- **CPU-bound parsing runs off the async workers** (`spawn_blocking`) and **before** any database transaction is opened.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name: never write the name of any other product in code, tests, commits or notes.
- Fictional test data only. Build hostile files in code in the tests; never commit large binary fixtures.
- Every new user-facing code is a `kernel::Code`, declared once, with `error.<code>` texts in both en and nl.

```lightjob-scope
backend/crates/bank/src/model.rs
backend/crates/inbox/src/lib.rs
backend/crates/rompslomp/src/lib.rs
backend/crates/inbox/Cargo.toml
backend/crates/bank/Cargo.toml
backend/crates/api/src/routes/rompslomp_xlsx.rs
backend/crates/api/src/routes/inbox_upload.rs
backend/crates/api/src/routes/bank.rs
backend/crates/bank/tests/import.rs
backend/Cargo.toml
backend/Cargo.lock
backend/crates/kernel/src/lib.rs
backend/crates/kernel/src/xml_path.rs
backend/crates/kernel/src/codes.rs
backend/crates/kernel/tests/xml_path.rs
backend/crates/inbox/src/ubl_read.rs
backend/crates/inbox/src/ubl_text.rs
backend/crates/inbox/src/upload.rs
backend/crates/inbox/tests/hostile_xml.rs
backend/crates/peppol/src/inbound.rs
backend/crates/bank/src/camt.rs
backend/crates/bank/src/commands.rs
backend/crates/bank/tests/hostile_camt.rs
backend/crates/rompslomp/Cargo.toml
backend/crates/rompslomp/src/xlsx.rs
backend/crates/rompslomp/src/xlsx_bounds.rs
backend/crates/rompslomp/tests/hostile_xlsx.rs
backend/crates/api/src/routes/imports.rs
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

R1: `kernel::xml_path::XmlPath` (pure, no new dependency in kernel).
- `XmlPath::new(max_depth)`; `open(&mut self, local_name: &str) -> Result<(), XmlTooDeep>`; `close(&mut self)`; `as_str(&self) -> &str` (the names below the root joined by `/`, exactly as the readers' current paths); `depth()`.
- `open` appends to one `String` and remembers the previous length; `close` truncates back to it. No allocation per tag beyond the string's growth.
- `MAX_XML_DEPTH = 64` as the shared limit.
- `close` on an empty path does nothing.

R2: The XML readers use it.
- `inbox/src/ubl_read.rs` and `bank/src/camt.rs` replace their own stack-and-join paths with `XmlPath`. Every path they compare against stays the same string, so their behaviour on valid files does not change. If `ubl_read.rs` would exceed 500 lines, move its text-extraction helpers to `inbox/src/ubl_text.rs`.
- Deeper than `MAX_XML_DEPTH`: the inbox reader returns its existing unreadable-document outcome with a new check code `xml_too_deep`; the CAMT reader returns `CamtError` with code `xml_too_deep` (HTTP 400). Peppol inbound records the inbound document as unreadable, as it does for other parse failures, and goes on with the next one.
- The readers also refuse more than 1,000,000 elements in one document with the same code, so wide-but-shallow files are bounded too.

R3: XML parsing off the runtime, before the transaction.
- Inbox upload, bank import and Peppol inbound parse in `tokio::task::spawn_blocking`, and only then open their database transaction. The parsed result moves into the transaction; nothing is parsed while a transaction is open.
- A `JoinError` maps to `AppError::Internal`, never a panic.

R4: Bounded XLSX (`rompslomp/src/xlsx_bounds.rs`, `xlsx.rs`).
- Before calamine sees the bytes, open the archive with the `zip` crate (add it as a direct dependency of `rompslomp` at the version already in `Cargo.lock`) and refuse when:
  - it has more than 64 entries, or
  - any entry declares more than 50 MiB uncompressed, or the sum of declared sizes is more than 100 MiB, or
  - any entry's compression ratio (uncompressed / compressed) is above 200.
- Declared sizes can lie. State in the delivery notes whether the locked `zip` and `calamine` versions stop decompressing at the declared size; if they do not, ask before going on.
- Read the first worksheet with calamine's streaming cell reader (`worksheet_cells_reader` or the equivalent in the locked version), never `worksheet_range_at`. Stop and refuse as soon as a cell lies beyond row 20,000 or column 64. Build only the rows that hold data, then apply the existing `MAX_DOCUMENTS` check.
- The result for valid exports is identical to today, row by row.
- Refusals use `AppError::Validation` with field `file` and code `spreadsheet_too_large`.
- The import route runs the read in `spawn_blocking`.

R5: Texts (en / nl).
- `xml_too_deep`: `This file is not a usable XML document: it is nested too deeply or too large.` / `Dit bestand is geen bruikbaar XML-document: het is te diep genest of te groot.`
- `spreadsheet_too_large`: `This spreadsheet is too large to import. Export at most 20,000 rows and 64 columns.` / `Dit spreadsheet is te groot om te importeren. Exporteer maximaal 20.000 rijen en 64 kolommen.`

R6: Tests.
- `kernel/tests/xml_path.rs` (new): E1.
- `inbox/tests/hostile_xml.rs` (new) and `bank/tests/hostile_camt.rs` (new): E2 and E3.
- `rompslomp/tests/hostile_xlsx.rs` (new): E4 and E5, with archives built in the test with the `zip` crate.
- Existing UBL, CAMT, Peppol and XLSX tests keep passing unchanged.

R7: Where the parsing moves (v2).
- `CamtError::XmlTooDeep` (in `bank/src/model.rs`) carries `xml_too_deep`.
- The spreadsheet read runs in `spawn_blocking` in `api/src/routes/rompslomp_xlsx.rs`.
- Commands parse when they are built, never inside `run`: `UploadInboxDocument::read` and `ImportStatement::read` are async constructors that parse in `spawn_blocking`; the sync constructors parse at construction; `ImportStatement::from_base64` replaces the struct literal in `bank/tests/import.rs` with identical assertions. The inbox and bank routes call the async constructors.
- The row cap admits a header plus the batch maximum plus one data row, so a batch one over the maximum still answers `batch_too_large`; beyond that, or from column 64 on, the reader stops with `spreadsheet_too_large`.

- (v3) `inbox` and `bank` depend on `tokio` (moved from their dev-dependencies) for `spawn_blocking`; a join error maps to `AppError::Internal`, as in `auth/src/password.rs`.
- (v4) New modules (`ubl_text.rs`, `xlsx_bounds.rs`) are declared in their crate's `lib.rs` like every other module; no `#[path]` attributes.

## Edge cases

E1: Path tracker. Opening `Invoice`, `cac:AccountingSupplierParty` local names and closing them yields the same strings as the old join. Depth 64 opens, depth 65 is refused. Ten thousand open/close pairs at depth 3 leave the string capacity bounded.

E2: Deep XML. A UBL file and a CAMT file each with 100,000 nested elements under a valid root are refused with `xml_too_deep` in well under a second in a debug build (assert under 2 seconds).

E3: Wide XML. A valid root with 1,000,001 empty siblings is refused with `xml_too_deep`. A real-sized valid file still parses.

E4: Sparse sheet. A workbook whose sheet has cells at `A1` and `XFD1048576` is refused with `spreadsheet_too_large` without allocating a dense range (the test simply completes quickly and the process survives).

E5: Zip bomb. An archive with one entry whose declared size is 60 MiB, and one whose ratio is above 200, are refused with `spreadsheet_too_large` before calamine is called.

## Deviations
None.
