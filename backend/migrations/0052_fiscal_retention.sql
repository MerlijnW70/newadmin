REVOKE DELETE ON organizations, users FROM app_tenant;

DROP POLICY organizations_tenant ON organizations;

CREATE POLICY organizations_tenant_select ON organizations FOR SELECT
    USING (id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY organizations_tenant_insert ON organizations FOR INSERT
    WITH CHECK (id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

CREATE POLICY organizations_tenant_update ON organizations FOR UPDATE
    USING (id = NULLIF(current_setting('app.tenant_id', true), '')::uuid)
    WITH CHECK (id = NULLIF(current_setting('app.tenant_id', true), '')::uuid);

DO $$
DECLARE
    fk record;
BEGIN
    FOR fk IN
        SELECT c.conname, c.conrelid::regclass AS tbl, c.confrelid::regclass AS ref,
            (SELECT string_agg(quote_ident(a.attname), ', ' ORDER BY k.n)
             FROM unnest(c.conkey) WITH ORDINALITY AS k(attnum, n)
             JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.attnum) AS cols,
            (SELECT string_agg(quote_ident(a.attname), ', ' ORDER BY k.n)
             FROM unnest(c.confkey) WITH ORDINALITY AS k(attnum, n)
             JOIN pg_attribute a ON a.attrelid = c.confrelid AND a.attnum = k.attnum) AS ref_cols
        FROM pg_constraint c
        WHERE c.contype = 'f'
          AND c.confrelid IN ('organizations'::regclass, 'users'::regclass)
          AND c.conrelid IN (
              'audit_log'::regclass, 'documents'::regclass, 'payments'::regclass,
              'bank_statements'::regclass, 'bank_transactions'::regclass,
              'bank_matches'::regclass, 'inbox_documents'::regclass,
              'peppol_transmissions'::regclass, 'peppol_transmission_events'::regclass,
              'mail_messages'::regclass, 'mail_attachments'::regclass,
              'mail_events'::regclass, 'import_runs'::regclass, 'import_refs'::regclass,
              'reminders'::regclass)
        ORDER BY c.conrelid::regclass::text, c.conname
    LOOP
        EXECUTE format(
            'ALTER TABLE %s DROP CONSTRAINT %I, ADD CONSTRAINT %I FOREIGN KEY (%s) '
            'REFERENCES %s (%s) ON DELETE RESTRICT',
            fk.tbl, fk.conname, fk.conname, fk.cols, fk.ref, fk.ref_cols);
    END LOOP;
END
$$;

CREATE FUNCTION fiscal_append_only() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'immutable: % rows cannot be changed (%)', TG_TABLE_NAME, TG_OP
        USING ERRCODE = 'P0001';
END;
$$;

CREATE TRIGGER audit_log_append_only
    BEFORE UPDATE OR DELETE ON audit_log
    FOR EACH ROW EXECUTE FUNCTION fiscal_append_only();

CREATE TRIGGER bank_statements_append_only
    BEFORE UPDATE OR DELETE ON bank_statements
    FOR EACH ROW EXECUTE FUNCTION fiscal_append_only();

CREATE TRIGGER bank_matches_append_only
    BEFORE UPDATE OR DELETE ON bank_matches
    FOR EACH ROW EXECUTE FUNCTION fiscal_append_only();

CREATE TRIGGER bank_transactions_append_only
    BEFORE DELETE ON bank_transactions
    FOR EACH ROW EXECUTE FUNCTION fiscal_append_only();

CREATE TRIGGER inbox_documents_append_only
    BEFORE DELETE ON inbox_documents
    FOR EACH ROW EXECUTE FUNCTION fiscal_append_only();

CREATE TRIGGER peppol_transmissions_append_only
    BEFORE DELETE ON peppol_transmissions
    FOR EACH ROW EXECUTE FUNCTION fiscal_append_only();

CREATE TRIGGER peppol_transmission_events_append_only
    BEFORE DELETE ON peppol_transmission_events
    FOR EACH ROW EXECUTE FUNCTION fiscal_append_only();

CREATE TRIGGER mail_messages_append_only
    BEFORE DELETE ON mail_messages
    FOR EACH ROW EXECUTE FUNCTION fiscal_append_only();

CREATE TRIGGER mail_attachments_append_only
    BEFORE DELETE ON mail_attachments
    FOR EACH ROW EXECUTE FUNCTION fiscal_append_only();

CREATE TRIGGER mail_events_append_only
    BEFORE DELETE ON mail_events
    FOR EACH ROW EXECUTE FUNCTION fiscal_append_only();

CREATE TRIGGER import_runs_append_only
    BEFORE UPDATE OR DELETE ON import_runs
    FOR EACH ROW EXECUTE FUNCTION fiscal_append_only();

CREATE TRIGGER import_refs_append_only
    BEFORE UPDATE OR DELETE ON import_refs
    FOR EACH ROW EXECUTE FUNCTION fiscal_append_only();

CREATE FUNCTION inbox_documents_received_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF (OLD.raw, OLD.raw_sha256, OLD.file, OLD.content_type, OLD.file_name, OLD.source,
        OLD.external_id, OLD.sender_scheme, OLD.sender_value)
        IS DISTINCT FROM
       (NEW.raw, NEW.raw_sha256, NEW.file, NEW.content_type, NEW.file_name, NEW.source,
        NEW.external_id, NEW.sender_scheme, NEW.sender_value) THEN
        RAISE EXCEPTION 'immutable: inbox document % is received', OLD.id
            USING ERRCODE = 'P0001';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER inbox_documents_received_guard
    BEFORE UPDATE ON inbox_documents
    FOR EACH ROW EXECUTE FUNCTION inbox_documents_received_guard();
