ALTER TABLE audit_log
    ADD COLUMN subject_type text NULL
        CHECK (subject_type IN ('client', 'document', 'payment', 'proposal')),
    ADD COLUMN subject_id uuid NULL,
    ADD COLUMN proposal_id uuid NULL,
    ADD COLUMN ai_model text NULL CHECK (char_length(ai_model) BETWEEN 1 AND 100),
    ADD CONSTRAINT audit_log_subject_check
        CHECK ((subject_type IS NULL) = (subject_id IS NULL));

CREATE INDEX audit_log_subject_idx ON audit_log (organization_id, subject_type, subject_id, id);

ALTER TABLE ai_proposals
    ADD COLUMN origin text NOT NULL DEFAULT 'api' CHECK (origin IN ('chat', 'api', 'mcp')),
    ADD COLUMN model text NULL CHECK (char_length(model) BETWEEN 1 AND 100),
    ADD COLUMN rationale text NULL CHECK (char_length(rationale) BETWEEN 1 AND 4000),
    ADD COLUMN usage_id uuid NULL REFERENCES ai_usage(id);

CREATE FUNCTION documents_finalized_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status = 'draft' THEN
        IF TG_OP = 'DELETE' THEN
            RETURN OLD;
        END IF;
        RETURN NEW;
    END IF;
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'immutable: document % is finalized', OLD.id USING ERRCODE = 'P0001';
    END IF;
    IF (to_jsonb(OLD) - 'status' - 'version' - 'updated_at')
        <> (to_jsonb(NEW) - 'status' - 'version' - 'updated_at') THEN
        RAISE EXCEPTION 'immutable: document % is finalized', OLD.id USING ERRCODE = 'P0001';
    END IF;
    IF NEW.status <> OLD.status
        AND NOT (OLD.status = 'sent' AND NEW.status IN ('accepted', 'declined')) THEN
        RAISE EXCEPTION 'immutable: document % cannot move from % to %',
            OLD.id, OLD.status, NEW.status USING ERRCODE = 'P0001';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER documents_finalized_guard
    BEFORE UPDATE OR DELETE ON documents
    FOR EACH ROW EXECUTE FUNCTION documents_finalized_guard();

CREATE FUNCTION document_lines_locked(document uuid, inserting boolean) RETURNS boolean
LANGUAGE sql STABLE AS $$
    SELECT EXISTS (
        SELECT 1 FROM documents d
        WHERE d.id = document AND d.status <> 'draft'
        AND NOT (inserting AND d.status = 'imported' AND d.version = 1
            AND d.xmin = pg_current_xact_id()::xid)
    )
$$;

CREATE FUNCTION document_lines_finalized_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP <> 'INSERT' AND document_lines_locked(OLD.document_id, false) THEN
        RAISE EXCEPTION 'immutable: lines of document % are finalized', OLD.document_id
            USING ERRCODE = 'P0001';
    END IF;
    IF TG_OP <> 'DELETE' AND document_lines_locked(NEW.document_id, TG_OP = 'INSERT') THEN
        RAISE EXCEPTION 'immutable: lines of document % are finalized', NEW.document_id
            USING ERRCODE = 'P0001';
    END IF;
    IF TG_OP = 'DELETE' THEN
        RETURN OLD;
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER document_lines_finalized_guard
    BEFORE INSERT OR UPDATE OR DELETE ON document_lines
    FOR EACH ROW EXECUTE FUNCTION document_lines_finalized_guard();

CREATE FUNCTION document_line_tiers_finalized_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP <> 'INSERT' AND document_lines_locked(
        (SELECT document_id FROM document_lines WHERE id = OLD.line_id), false) THEN
        RAISE EXCEPTION 'immutable: tiers of line % are finalized', OLD.line_id
            USING ERRCODE = 'P0001';
    END IF;
    IF TG_OP <> 'DELETE' AND document_lines_locked(
        (SELECT document_id FROM document_lines WHERE id = NEW.line_id), TG_OP = 'INSERT') THEN
        RAISE EXCEPTION 'immutable: tiers of line % are finalized', NEW.line_id
            USING ERRCODE = 'P0001';
    END IF;
    IF TG_OP = 'DELETE' THEN
        RETURN OLD;
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER document_line_tiers_finalized_guard
    BEFORE INSERT OR UPDATE OR DELETE ON document_line_tiers
    FOR EACH ROW EXECUTE FUNCTION document_line_tiers_finalized_guard();

CREATE FUNCTION payments_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'immutable: payment % cannot be deleted', OLD.id USING ERRCODE = 'P0001';
    END IF;
    IF OLD.voided_at IS NOT NULL OR OLD.voided_by IS NOT NULL OR OLD.void_reason IS NOT NULL
        OR (to_jsonb(OLD) - 'voided_at' - 'voided_by' - 'void_reason')
        <> (to_jsonb(NEW) - 'voided_at' - 'voided_by' - 'void_reason') THEN
        RAISE EXCEPTION 'immutable: payment % is recorded', OLD.id USING ERRCODE = 'P0001';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER payments_guard
    BEFORE UPDATE OR DELETE ON payments
    FOR EACH ROW EXECUTE FUNCTION payments_guard();
