ALTER TABLE document_lines
    ADD COLUMN kind text NOT NULL DEFAULT 'item' CHECK (kind IN ('item', 'discount')),
    ADD COLUMN optional boolean NOT NULL DEFAULT false,
    ADD CONSTRAINT document_lines_discount_not_optional CHECK (NOT (kind = 'discount' AND optional));

CREATE TABLE document_line_tiers (
    line_id uuid NOT NULL REFERENCES document_lines(id) ON DELETE CASCADE,
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    from_quantity numeric(16, 4) NOT NULL CHECK (from_quantity > 0),
    unit_price numeric(18, 4) NOT NULL,
    PRIMARY KEY (line_id, from_quantity)
);

GRANT SELECT, INSERT, DELETE ON document_line_tiers TO app_tenant;

ALTER TABLE document_line_tiers ENABLE ROW LEVEL SECURITY;
ALTER TABLE document_line_tiers FORCE ROW LEVEL SECURITY;

CREATE POLICY document_line_tiers_tenant ON document_line_tiers FOR ALL
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
