CREATE TABLE clients (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('company', 'person')),
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 200),
    email citext NULL,
    phone text NULL CHECK (char_length(phone) <= 40),
    vat_number text NULL,
    coc_number text NULL,
    street text NULL CHECK (char_length(street) <= 200),
    postal_code text NULL CHECK (char_length(postal_code) <= 20),
    city text NULL CHECK (char_length(city) <= 100),
    country_code text NOT NULL DEFAULT 'NL' CHECK (country_code ~ '^[A-Z]{2}$'),
    payment_term_days integer NOT NULL DEFAULT 30 CHECK (payment_term_days BETWEEN 0 AND 365),
    notes text NULL CHECK (char_length(notes) <= 2000),
    archived_at timestamptz NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    version integer NOT NULL DEFAULT 1 CHECK (version >= 1)
);

CREATE INDEX clients_name_idx ON clients (organization_id, lower(name), id);

GRANT SELECT, INSERT, UPDATE ON clients TO app_tenant;

ALTER TABLE clients ENABLE ROW LEVEL SECURITY;
ALTER TABLE clients FORCE ROW LEVEL SECURITY;

CREATE POLICY clients_tenant ON clients FOR ALL
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
