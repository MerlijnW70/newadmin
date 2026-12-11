CREATE TABLE payments (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    document_id uuid NOT NULL REFERENCES documents(id),
    amount numeric(14, 2) NOT NULL CHECK (amount <> 0),
    paid_on date NOT NULL,
    method text NOT NULL CHECK (method IN ('bank_transfer', 'cash', 'card', 'direct_debit', 'payment_provider', 'other')),
    reference text NULL CHECK (char_length(reference) BETWEEN 1 AND 140),
    note text NULL CHECK (char_length(note) BETWEEN 1 AND 500),
    created_by uuid NOT NULL REFERENCES users(id),
    created_at timestamptz NOT NULL DEFAULT now(),
    voided_at timestamptz NULL,
    voided_by uuid NULL REFERENCES users(id),
    void_reason text NULL CHECK (char_length(void_reason) BETWEEN 1 AND 200),
    CONSTRAINT payments_void_consistency_check
        CHECK ((voided_at IS NULL AND voided_by IS NULL AND void_reason IS NULL)
            OR (voided_at IS NOT NULL AND voided_by IS NOT NULL AND void_reason IS NOT NULL))
);

CREATE INDEX payments_organization_document_idx ON payments (organization_id, document_id);

GRANT SELECT, INSERT, UPDATE ON payments TO app_tenant;

ALTER TABLE payments ENABLE ROW LEVEL SECURITY;
ALTER TABLE payments FORCE ROW LEVEL SECURITY;

CREATE POLICY payments_tenant_select ON payments FOR SELECT
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY payments_tenant_insert ON payments FOR INSERT
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY payments_tenant_update ON payments FOR UPDATE
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
