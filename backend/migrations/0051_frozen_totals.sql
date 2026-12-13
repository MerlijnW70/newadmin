ALTER TABLE documents ADD COLUMN frozen_totals jsonb NULL;

ALTER TABLE documents DROP CONSTRAINT documents_draft_consistency_check;

ALTER TABLE documents
    ADD CONSTRAINT documents_draft_consistency_check
        CHECK ((status = 'draft' AND number IS NULL AND issue_date IS NULL
                AND seller IS NULL AND buyer IS NULL AND frozen_totals IS NULL)
            OR (status <> 'draft' AND number IS NOT NULL AND issue_date IS NOT NULL
                AND seller IS NOT NULL AND buyer IS NOT NULL));

CREATE OR REPLACE FUNCTION documents_finalized_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status = 'draft' THEN
        IF TG_OP = 'DELETE' THEN
            RETURN OLD;
        END IF;
        IF NEW.status <> 'draft' AND NEW.frozen_totals IS NULL THEN
            RAISE EXCEPTION 'document % leaves draft without frozen totals', NEW.id
                USING ERRCODE = 'check_violation';
        END IF;
        RETURN NEW;
    END IF;
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'immutable: document % is finalized', OLD.id USING ERRCODE = 'P0001';
    END IF;
    IF OLD.frozen_totals IS NOT NULL
        AND NEW.frozen_totals IS DISTINCT FROM OLD.frozen_totals THEN
        RAISE EXCEPTION 'immutable: document % is finalized', OLD.id USING ERRCODE = 'P0001';
    END IF;
    IF (to_jsonb(OLD) - 'status' - 'version' - 'updated_at' - 'frozen_totals')
        <> (to_jsonb(NEW) - 'status' - 'version' - 'updated_at' - 'frozen_totals') THEN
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
