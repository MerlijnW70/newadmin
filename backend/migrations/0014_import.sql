ALTER TABLE documents DROP CONSTRAINT documents_status_check;
ALTER TABLE documents DROP CONSTRAINT documents_kind_status_check;
ALTER TABLE documents DROP CONSTRAINT documents_credit_note_relation_check;

ALTER TABLE documents
    ADD COLUMN source_status text NULL CHECK (char_length(source_status) <= 40);

ALTER TABLE documents
    ADD CONSTRAINT documents_status_check
        CHECK (status IN ('draft', 'issued', 'sent', 'accepted', 'declined', 'imported')),
    ADD CONSTRAINT documents_kind_status_check
        CHECK ((kind = 'invoice' AND status IN ('draft', 'issued', 'imported'))
            OR (kind = 'quote' AND status IN ('draft', 'sent', 'accepted', 'declined', 'imported'))
            OR (kind = 'credit_note' AND status IN ('draft', 'issued', 'imported'))),
    ADD CONSTRAINT documents_credit_note_relation_check
        CHECK (kind <> 'credit_note' OR status = 'imported' OR relation IS NOT DISTINCT FROM 'credits');

CREATE TABLE import_refs (
    organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    source text NOT NULL CHECK (source IN ('manual', 'rompslomp')),
    record_kind text NOT NULL CHECK (record_kind IN ('client', 'document')),
    external_id text NOT NULL CHECK (char_length(external_id) BETWEEN 1 AND 100),
    target_id uuid NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (organization_id, source, record_kind, external_id)
);

CREATE TABLE import_runs (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id uuid NOT NULL,
    source text NOT NULL,
    report jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

GRANT SELECT, INSERT ON import_refs TO app_tenant;
GRANT SELECT, INSERT ON import_runs TO app_tenant;

ALTER TABLE import_refs ENABLE ROW LEVEL SECURITY;
ALTER TABLE import_refs FORCE ROW LEVEL SECURITY;
ALTER TABLE import_runs ENABLE ROW LEVEL SECURITY;
ALTER TABLE import_runs FORCE ROW LEVEL SECURITY;

CREATE POLICY import_refs_tenant ON import_refs FOR ALL
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY import_runs_tenant ON import_runs FOR ALL
    USING (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (organization_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);
