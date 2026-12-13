CREATE UNIQUE INDEX documents_invoice_number_key ON documents (organization_id, number)
    WHERE kind IN ('invoice', 'credit_note') AND number IS NOT NULL;

CREATE FUNCTION documents_credit_client_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.relation = 'credits' AND NEW.related_document_id IS NOT NULL
        AND NEW.client_id IS DISTINCT FROM
        (SELECT client_id FROM documents WHERE id = NEW.related_document_id) THEN
        RAISE EXCEPTION 'credit note % must keep the client of its invoice', NEW.id
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER documents_credit_client_guard
    BEFORE INSERT OR UPDATE ON documents
    FOR EACH ROW EXECUTE FUNCTION documents_credit_client_guard();

CREATE FUNCTION documents_chronology_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status = 'draft' AND NEW.status <> 'draft' AND EXISTS (
        SELECT 1 FROM documents other
        WHERE other.organization_id = NEW.organization_id
          AND other.id <> NEW.id
          AND other.status <> 'draft'
          AND other.issue_date > NEW.issue_date
          AND (other.kind = NEW.kind
               OR (other.kind IN ('invoice', 'credit_note')
                   AND NEW.kind IN ('invoice', 'credit_note')))) THEN
        RAISE EXCEPTION 'document % is dated before the last issued document', NEW.id
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER documents_chronology_guard
    BEFORE UPDATE ON documents
    FOR EACH ROW EXECUTE FUNCTION documents_chronology_guard();
