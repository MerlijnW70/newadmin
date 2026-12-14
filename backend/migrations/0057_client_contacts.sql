CREATE TABLE client_contacts (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    client_id uuid NOT NULL REFERENCES clients(id) ON DELETE CASCADE,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 200),
    job_title text NULL CHECK (char_length(job_title) <= 100),
    email citext NULL,
    phone text NULL CHECK (char_length(phone) <= 40),
    is_primary boolean NOT NULL DEFAULT false,
    receives_invoices boolean NOT NULL DEFAULT false,
    receives_quotes boolean NOT NULL DEFAULT false,
    receives_reminders boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    version integer NOT NULL DEFAULT 1 CHECK (version >= 1),
    seq bigint GENERATED ALWAYS AS IDENTITY,
    CONSTRAINT client_contacts_roles_need_email CHECK (
        email IS NOT NULL OR NOT (receives_invoices OR receives_quotes OR receives_reminders)
    )
);

CREATE UNIQUE INDEX client_contacts_primary_idx ON client_contacts (client_id) WHERE is_primary;
CREATE UNIQUE INDEX client_contacts_client_seq_idx ON client_contacts (client_id, seq);

GRANT SELECT, INSERT, UPDATE, DELETE ON client_contacts TO app_tenant;

ALTER TABLE client_contacts ENABLE ROW LEVEL SECURITY;
ALTER TABLE client_contacts FORCE ROW LEVEL SECURITY;

CREATE POLICY client_contacts_tenant ON client_contacts FOR ALL
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
