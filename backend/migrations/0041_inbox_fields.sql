ALTER TABLE inbox_documents
    ADD COLUMN fields_source text NULL,
    ADD COLUMN fields_by uuid NULL REFERENCES users(id) ON DELETE SET NULL,
    ADD COLUMN fields_at timestamptz NULL;

UPDATE inbox_documents SET fields_source = 'ubl' WHERE status IN ('received', 'invalid');

ALTER TABLE inbox_documents
    ADD CONSTRAINT inbox_documents_fields_source_check
        CHECK (fields_source IN ('ubl', 'manual', 'ai')),
    ADD CONSTRAINT inbox_documents_received_fields_check
        CHECK (status <> 'received' OR fields_source IS NOT NULL);

GRANT UPDATE (
    status, check_failures, kind, number, issue_date, due_date, currency, supplier_name,
    supplier_vat, supplier_coc, payee_iban, tax_exclusive_cents, tax_cents,
    tax_inclusive_cents, payable_cents, lines, fields_source, fields_by, fields_at
) ON inbox_documents TO app_tenant;

CREATE POLICY inbox_documents_tenant_update ON inbox_documents FOR UPDATE
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
