CREATE TABLE inbox_documents (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    source text NOT NULL CHECK (source IN ('peppol')),
    external_id text NOT NULL,
    raw text NOT NULL,
    raw_sha256 bytea NOT NULL CHECK (octet_length(raw_sha256) = 32),
    status text NOT NULL CHECK (status IN ('received', 'invalid')),
    error_code text NULL CHECK (char_length(error_code) BETWEEN 1 AND 100),
    check_failures text[] NOT NULL DEFAULT '{}',
    kind text NULL CHECK (kind IN ('invoice', 'credit_note')),
    number text NULL,
    issue_date date NULL,
    due_date date NULL,
    currency text NULL,
    supplier_name text NULL,
    supplier_vat text NULL,
    supplier_coc text NULL,
    sender_scheme text NULL,
    sender_value text NULL,
    payee_iban text NULL,
    tax_exclusive_cents bigint NULL,
    tax_cents bigint NULL,
    tax_inclusive_cents bigint NULL,
    payable_cents bigint NULL,
    lines jsonb NOT NULL DEFAULT '[]',
    received_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT inbox_documents_external_key UNIQUE (tenant_id, source, external_id),
    CONSTRAINT inbox_documents_error_check
        CHECK ((status = 'invalid') = (error_code IS NOT NULL))
);

CREATE INDEX inbox_documents_received_idx
    ON inbox_documents (tenant_id, received_at DESC, id DESC);

CREATE TABLE peppol_unroutable (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    message_id text NOT NULL UNIQUE,
    receiver_scheme text NULL,
    receiver_value text NULL,
    reason text NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 100),
    raw_sha256 bytea NOT NULL CHECK (octet_length(raw_sha256) = 32),
    at timestamptz NOT NULL DEFAULT now()
);

GRANT SELECT, INSERT ON inbox_documents TO app_tenant;

ALTER TABLE inbox_documents ENABLE ROW LEVEL SECURITY;
ALTER TABLE inbox_documents FORCE ROW LEVEL SECURITY;
ALTER TABLE peppol_unroutable ENABLE ROW LEVEL SECURITY;
ALTER TABLE peppol_unroutable FORCE ROW LEVEL SECURITY;

CREATE POLICY inbox_documents_tenant_select ON inbox_documents FOR SELECT
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY inbox_documents_tenant_insert ON inbox_documents FOR INSERT
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
