CREATE TABLE documents (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('quote', 'invoice')),
    status text NOT NULL DEFAULT 'draft' CHECK (status IN ('draft')),
    client_id uuid NOT NULL REFERENCES clients(id),
    locale text NOT NULL CHECK (locale IN ('nl', 'en')),
    currency text NOT NULL DEFAULT 'EUR' CHECK (currency = 'EUR'),
    discount_basis_points integer NULL CHECK (discount_basis_points BETWEEN 0 AND 10000),
    notes text NULL CHECK (char_length(notes) <= 4000),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    version integer NOT NULL DEFAULT 1 CHECK (version >= 1)
);

CREATE INDEX documents_created_idx ON documents (organization_id, created_at DESC, id DESC);

CREATE TABLE document_lines (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    document_id uuid NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    position integer NOT NULL CHECK (position >= 1),
    description text NOT NULL CHECK (char_length(description) BETWEEN 1 AND 2000),
    quantity numeric(16, 4) NOT NULL,
    unit text NOT NULL,
    unit_price numeric(18, 4) NOT NULL,
    vat_category text NOT NULL CHECK (vat_category IN ('S', 'Z', 'E', 'AE', 'K', 'G', 'O')),
    vat_basis_points integer NOT NULL CHECK (vat_basis_points BETWEEN 0 AND 10000),
    CONSTRAINT document_lines_position_key UNIQUE (document_id, position) DEFERRABLE INITIALLY DEFERRED
);

GRANT SELECT, INSERT, UPDATE ON documents TO app_tenant;
GRANT SELECT, INSERT, UPDATE, DELETE ON document_lines TO app_tenant;

ALTER TABLE documents ENABLE ROW LEVEL SECURITY;
ALTER TABLE documents FORCE ROW LEVEL SECURITY;

CREATE POLICY documents_tenant ON documents FOR ALL
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

ALTER TABLE document_lines ENABLE ROW LEVEL SECURITY;
ALTER TABLE document_lines FORCE ROW LEVEL SECURITY;

CREATE POLICY document_lines_tenant ON document_lines FOR ALL
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
