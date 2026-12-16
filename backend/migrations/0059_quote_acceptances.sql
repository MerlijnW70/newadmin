CREATE TABLE quote_acceptances (
    document_id uuid PRIMARY KEY REFERENCES documents(id),
    tenant_id uuid NOT NULL REFERENCES organizations(id),
    signer_name text NOT NULL
        CHECK (signer_name = btrim(signer_name) AND char_length(signer_name) BETWEEN 1 AND 200),
    signer_email text NULL,
    channel text NOT NULL CHECK (channel IN ('manual','portal')),
    accepted_at timestamptz NOT NULL DEFAULT now(),
    recorded_by uuid NULL REFERENCES users(id),
    included_optional jsonb NOT NULL CHECK (jsonb_typeof(included_optional) = 'array'),
    quantities jsonb NOT NULL CHECK (jsonb_typeof(quantities) = 'array'),
    totals jsonb NOT NULL CHECK (jsonb_typeof(totals) = 'object')
);

GRANT SELECT, INSERT ON quote_acceptances TO app_tenant;

ALTER TABLE quote_acceptances ENABLE ROW LEVEL SECURITY;
ALTER TABLE quote_acceptances FORCE ROW LEVEL SECURITY;

CREATE POLICY quote_acceptances_tenant ON quote_acceptances FOR ALL
    USING (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (tenant_id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE FUNCTION quote_acceptances_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP <> 'INSERT' THEN
        RAISE EXCEPTION 'immutable: acceptance of quote % cannot be changed (%)',
            OLD.document_id, TG_OP USING ERRCODE = 'P0001';
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM documents d
        WHERE d.id = NEW.document_id AND d.organization_id = NEW.tenant_id
        AND d.kind = 'quote' AND d.status = 'accepted'
        AND d.xmin = pg_current_xact_id()::xid
    ) THEN
        RAISE EXCEPTION 'quote % is not accepted in this transaction', NEW.document_id
            USING ERRCODE = 'P0001';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER quote_acceptances_guard
    BEFORE INSERT OR UPDATE OR DELETE ON quote_acceptances
    FOR EACH ROW EXECUTE FUNCTION quote_acceptances_guard();
