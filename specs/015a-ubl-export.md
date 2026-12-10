# 015a: UBL 2.1 E-Invoice Export (EN 16931 / Peppol BIS Billing 3.0 / NLCIUS)

## Overview
Issued invoices and credit notes can be downloaded as a **UBL 2.1 XML** file. The file follows the European e-invoicing standard **EN 16931**, using the **Peppol BIS Billing 3.0** customization, which NLCIUS accepts. Dutch government and most accounting packages read this format. Sending it over the Peppol network is a later job; this job produces the file.

**What is generated**

| Document | UBL root | Type code |
|---|---|---|
| Issued invoice | `Invoice` | 380 |
| Issued credit note | `CreditNote` | 381, with a `BillingReference` to the credited invoice |

Every amount comes from the document's frozen data:
- the seller and buyer snapshots (014c);
- the stored lines;
- the totals engine (009), which already follows EN 16931.

So the XML always matches what was issued.

**What is not generated**
- **Drafts:** they are not final.
- **Quotes:** UBL Billing has no quote profile.
- **Imported documents (014e1):** their authoritative amounts come from another system, and recomputing them can differ.

Any of these returns 409 `not_exportable_status` or `not_exportable_kind` (v3).

Ground rules, as before:
- Add only what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name.
- Fictional test data only.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0016_buyer_reference.sql
backend/crates/documents/src/header.rs
backend/crates/documents/src/model.rs
backend/crates/documents/src/relation.rs
backend/crates/documents/src/view.rs
backend/crates/documents/src/source.rs
backend/crates/documents/src/validate.rs
backend/crates/documents/tests/documents.rs
backend/crates/documents/tests/documents_list.rs
backend/crates/documents/tests/extras.rs
backend/crates/documents/tests/lines.rs
backend/crates/importer/src/documents.rs
backend/crates/importer/tests/import_documents.rs
backend/crates/invoicing/tests/convert.rs
backend/crates/invoicing/tests/credit.rs
backend/crates/invoicing/tests/issue.rs
backend/crates/invoicing/tests/quote.rs
backend/crates/einvoice/Cargo.toml
backend/crates/einvoice/src/lib.rs
backend/crates/einvoice/src/codes.rs
backend/crates/einvoice/src/parties.rs
backend/crates/einvoice/src/lines.rs
backend/crates/einvoice/src/totals.rs
backend/crates/einvoice/src/writer.rs
backend/crates/einvoice/src/rules.rs
backend/crates/einvoice/tests/ubl.rs
backend/crates/einvoice/tests/fixtures/invoice.xml
backend/crates/einvoice/tests/fixtures/credit_note.xml
backend/crates/api/Cargo.toml
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/einvoice.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/contract.rs
backend/crates/api/tests/einvoice_http.rs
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

R1: Buyer reference.

Peppol rule PEPPOL-EN16931-R003 requires a buyer reference (BT-10) or an order reference.
- **Migration `0016_buyer_reference.sql`:** `documents` gains `buyer_reference text NULL CHECK (char_length(buyer_reference) BETWEEN 1 AND 200)`.
- **Editing:** it is a field of `documents::HeaderInput`, so it is part of create and the header update (012a `update_header`), stored by both and included in the audit input. It is editable only on drafts, like the other header fields. It is validated in `header.rs`: trimmed, blank becomes null, 1 to 200 characters, otherwise 422 `buyer_reference` / `invalid_length`. Every existing place that constructs a `HeaderInput` (in `validate.rs`, the importer and the listed tests) gains `buyer_reference: None` (v3). The audit input always carries `buyer_reference`, as `null` when absent, like every other optional header field; tests that assert the audit header follow (v4). The `related` JSON gains `issue_date`, and tests that assert it follow (v4). `documents/tests/documents.rs` is at the 500-line limit after 012a2, so its list tests (the `e8_list_*` tests and their helpers) move unchanged into `documents/tests/documents_list.rs`, keeping every test (v5).
- **View:** it is returned in the document view.
- **Fallback:** when it is empty at export, the UBL `cbc:BuyerReference` is the document number.
- **No silent fallback:** the export response carries the header `x-buyer-reference-fallback: true` in that case, so the UI can tell the user.

R2: Crate `einvoice`.
- **Dependencies:** `kernel`, `documents` and `serde`, plus `quick-xml` at its current major version. `quick-xml` is the only new external crate and handles XML writing and escaping.
- **Function:** `to_ubl(document: &Document) -> AppResult<UblFile>`, where `UblFile = { xml: String, file_name: String, used_buyer_reference_fallback: bool }`.
- **Purity:** it is a pure function with no I/O and no clock. Every date comes from the document.

R3: Header (`writer.rs`), in UBL element order.

| Element | Value |
|---|---|
| `cbc:CustomizationID` | `urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0` |
| `cbc:ProfileID` | `urn:fdc:peppol.eu:2017:poacc:billing:01:1.0` |
| `cbc:ID` | document number |
| `cbc:IssueDate` | issue date |
| `cbc:DueDate` | due date (invoices only; on a credit note it goes in `cac:PaymentMeans/cbc:PaymentDueDate`) |
| `cbc:InvoiceTypeCode` / `cbc:CreditNoteTypeCode` | `380` / `381` |
| `cbc:Note` | the document notes, when present |
| `cbc:DocumentCurrencyCode` | the currency |
| `cbc:BuyerReference` | R1 |
| `cac:BillingReference/cac:InvoiceDocumentReference` | credit notes only: `cbc:ID` is the credited invoice's number and `cbc:IssueDate` its issue date (from `related`) |

R4: Parties (`parties.rs`).

**Seller** (`cac:AccountingSupplierParty/cac:Party`), from the seller snapshot:
- **`cbc:EndpointID`:**
  - with `schemeID="0106"` and the KvK number when present;
  - otherwise with `schemeID="9944"` and the VAT number;
  - with neither, the result is 409 `seller_identifier_missing`.
- **`cac:PartyName`**
- **`cac:PostalAddress`:**
  - `StreetName`, `CityName`, `PostalZone`;
  - `cac:Country/cbc:IdentificationCode`.
- **`cac:PartyTaxScheme`:** `CompanyID` is the VAT number; `cac:TaxScheme/cbc:ID` is `VAT`.
- **`cac:PartyLegalEntity`:**
  - `RegistrationName` is the legal name;
  - `CompanyID` is the KvK number with `schemeID="0106"`, when present.
- **`cac:Contact`:** `ElectronicMail` and `Telephone`, when present.

**Buyer** (`cac:AccountingCustomerParty/cac:Party`), from the buyer snapshot, uses the same structure.
- The buyer's `EndpointID` follows the same rule.
- When the buyer has neither KvK nor VAT number, the `EndpointID` is omitted. The XML is still EN 16931 valid, and `UblFile` gains `peppol_endpoint_missing: true`, which is exposed as the response header `x-peppol-endpoint-missing: true`.
- For a buyer of kind `person`:
  - `PartyLegalEntity/RegistrationName` is the buyer's name;
  - there is no `PartyTaxScheme`.

R5: Payment (`writer.rs`). This applies to invoices only.

| Element | Value |
|---|---|
| `cac:PaymentMeans/cbc:PaymentMeansCode` | `58` (SEPA credit transfer) |
| `cbc:PaymentID` | document number |
| `cac:PayeeFinancialAccount/cbc:ID` | seller IBAN |
| `cac:FinancialInstitutionBranch/cbc:ID` | BIC, when present |
| `cac:PaymentTerms/cbc:Note` | the payment term in the document's locale, e.g. `Betaling binnen 30 dagen` or `Payment within 30 days`, from the due date minus the issue date, via i18n keys |

- An invoice whose seller snapshot has no IBAN is 409 `seller_iban_missing`.

R6: Lines (`lines.rs`, `codes.rs`).
- **Each `item` line** becomes one `cac:InvoiceLine` (or `cac:CreditNoteLine`):
  - `cbc:ID` is the line position.
  - `cbc:InvoicedQuantity` (or `cbc:CreditedQuantity`) has a `unitCode` from UN/ECE Recommendation 20:

    | Unit | Code |
    |---|---|
    | piece | `H87` |
    | hour | `HUR` |
    | day | `DAY` |
    | week | `WEE` |
    | month | `MON` |
    | year | `ANN` |
    | kilometre | `KMT` |
    | metre | `MTR` |
    | square metre | `MTK` |
    | cubic metre | `MTQ` |
    | kilogram | `KGM` |
    | litre | `LTR` |
    | lump sum | `LS` |

  - `cbc:LineExtensionAmount` is the line net.
  - `cac:Item`:
    - `cbc:Name` is the first line of the description, at most 100 characters;
    - `cbc:Description` is the full description, when it differs from the name;
    - `cac:ClassifiedTaxCategory` holds `ID`, `Percent` and `TaxScheme/ID` `VAT`.
  - `cac:Price/cbc:PriceAmount` is the **effective** unit price (012b tiers), never negative.
- **Optional lines** (012b) exist only on quotes, and 014d conversion copies chosen lines as non-optional. A document handed to `to_ubl` that still has an optional line is refused as `ubl_inconsistent`, never silently dropped (v2).
- **Credit notes (v2):** 014d stores credit-note lines with negated quantities, so their nets and totals are negative. A UBL `CreditNote` carries positive amounts. For credit notes every quantity and amount taken from the document is negated (prices stay positive), and the R8 self-check runs on the negated values.
- **Credit-note payment (v2):** a credit note gets `cac:PaymentMeans` (code 58 plus `PaymentDueDate`, no IBAN requirement) only when it has a due date. 014c issues credit notes without one, so normally they have none.
- **Each `discount` line** becomes a document-level `cac:AllowanceCharge`:
  - `ChargeIndicator` is `false`;
  - `AllowanceChargeReason` is the line description;
  - `Amount` is the absolute line net;
  - `TaxCategory` is the line's VAT.
- **Document discount:** each VAT breakdown row with a non-zero `allowance` adds a document-level `cac:AllowanceCharge` with `ChargeIndicator` `false`, the reason from i18n (`Korting` / `Discount`) with its percentage, the amount, and that row's tax category.

R7: Tax and totals (`totals.rs`, `codes.rs`).
- **`cac:TaxTotal`:**
  - `cbc:TaxAmount` is `vat_total`;
  - one `cac:TaxSubtotal` per breakdown row, holding `TaxableAmount`, `TaxAmount` and a `TaxCategory` with `ID` and `Percent`.
- **Category exemption reasons:**

  | Category | Percent | Reason |
  |---|---|---|
  | `AE` | 0 | `cbc:TaxExemptionReasonCode` `VATEX-EU-AE` |
  | `K` | 0 | `VATEX-EU-IC` |
  | `G` | 0 | `VATEX-EU-G` |
  | `E` | 0 | `VATEX-EU-132` |
  | `O` | none | `VATEX-EU-O`; no `Percent` |

- **`cac:LegalMonetaryTotal`:**

  | Element | Value |
  |---|---|
  | `LineExtensionAmount` | sum of item lines |
  | `AllowanceTotalAmount` | discount lines plus document allowances, when non-zero |
  | `TaxExclusiveAmount` | tax-exclusive total |
  | `TaxInclusiveAmount` | tax-inclusive total |
  | `PayableAmount` | payable total |

- Every amount carries `currencyID`.

R8: Self-check (`rules.rs`). Before returning, `to_ubl` checks the EN 16931 calculation rules on its own output. Any violation is an internal error (`ubl_inconsistent`) and is never silently written.
- **BR-CO-10:** the sum of line amounts equals `LineExtensionAmount`.
- **BR-CO-13:** `TaxExclusiveAmount` equals `LineExtensionAmount` minus allowances.
- **BR-CO-14:** `TaxAmount` equals the sum of the subtotals.
- **BR-CO-15:** inclusive equals exclusive plus tax.
- **BR-S-08:** per category, `TaxableAmount` equals that category's lines minus its allowances.
- **BR-27:** no price is negative.

R9: HTTP (`routes/einvoice.rs`).
- **Route:** `GET /api/v1/documents/{id}/ubl`, gated by `DocumentsRead`.
- **Success:** 200 with `content-type: application/xml; charset=utf-8` and `content-disposition: attachment; filename="<number>.xml"`.
  - The number is restricted to `[A-Za-z0-9._-]`; other characters become `_`.
  - The R1 and R4 headers are added when they apply.
- **Errors:**
  - a document that cannot be exported returns 409 `Conflict` with a code that names the reason: `not_exportable_status`, `not_exportable_kind`, `seller_iban_missing` or `seller_identifier_missing`. It uses the existing `AppError::Conflict` and standard error body; no error is re-mapped in the route (v3).
  - an unknown or other-tenant document returns 404.
- **Contract:** regenerated, with 52 operations after 014e3's 51.
- **i18n (v2):** the backend has no i18n module, so the nl/en texts for payment terms (with a singular form, `1 dag` / `1 day`) and the discount reason (`Korting 5%` with a decimal comma in nl, `Discount 5%` in en) are a static table in `einvoice/src/codes.rs`.
- **Related issue date (v2):** `RelatedDocument` in `relation.rs` gains `issue_date` for the credit note's `BillingReference`.

R10: Tests.
- **Golden files:** `fixtures/invoice.xml` and `fixtures/credit_note.xml` are exact expected outputs for fictional documents. They cover multiple VAT rates (21%, 9% and AE), a tiered line, a discount line and a document discount. The invoice fixture holds the placeholder `{{SELLER_IBAN}}`; the test builds a fictional IBAN at runtime (made-up BBAN, computed mod-97 check digits, checked with `kernel::iban`) and substitutes it before the exact comparison, so no IBAN literal is stored (v2).
- **Rule tests:** unit tests cover every R6 unit code, every R7 category, every R8 rule (with a tampered input producing `ubl_inconsistent`), and the escaping of `&`, `<` and `"` in descriptions.

## Edge cases

E1: Golden invoice. A fictional issued invoice with 4 item lines (21%, 21% tiered, 9%, AE 0%), 1 discount line and a 5% document discount (v4) produces exactly `fixtures/invoice.xml`. A constructed document with an optional line gives `ubl_inconsistent` (v2).

E2: Golden credit note. A credit note for that invoice produces exactly `fixtures/credit_note.xml`, with the `BillingReference`, positive amounts and no `PaymentMeans` (v2).

E3: Not exportable:
- a draft returns 409 `not_exportable_status`;
- a quote returns 409 `not_exportable_kind`;
- an imported invoice returns 409 `not_exportable_status`;
- a seller without IBAN returns `seller_iban_missing`;
- a seller without KvK and without VAT number returns `seller_identifier_missing`.

E4: Buyer reference.
- With `buyer_reference` `PO-778`, the XML contains `<cbc:BuyerReference>PO-778</cbc:BuyerReference>` and no fallback header.
- Without it, the XML contains the document number and `x-buyer-reference-fallback: true`.
- Setting `buyer_reference` on an issued document returns `not_editable`.

E5: A consumer buyer, of kind `person` with no KvK and no VAT number, gets no `EndpointID` and no `PartyTaxScheme`, and the response carries `x-peppol-endpoint-missing: true`.

E6: Reverse charge. An `AE` line gives a `TaxSubtotal` with `Percent` 0, `TaxExemptionReasonCode` `VATEX-EU-AE`, and a tax amount of `0.00`.

E7: HTTP.
- `GET /documents/{id}/ubl` returns 200 with the xml content type and the attachment filename.
- A number containing `/` is sanitized in the filename.
- Another tenant's document returns 404.
- A user without `DocumentsRead` gets 403.

## Deviations
None.
