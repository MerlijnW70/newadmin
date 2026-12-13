CREATE FUNCTION bank_transaction_balance(transaction uuid) RETURNS void
LANGUAGE plpgsql AS $$
DECLARE
    current_status text;
    expected numeric(14, 2);
    linked numeric(14, 2);
BEGIN
    SELECT status, amount INTO current_status, expected
        FROM bank_transactions WHERE id = transaction;
    IF current_status IS DISTINCT FROM 'matched' THEN
        RETURN;
    END IF;
    SELECT COALESCE(SUM(p.amount), 0) INTO linked
        FROM bank_matches m JOIN payments p ON p.id = m.payment_id
        WHERE m.transaction_id = transaction AND p.voided_at IS NULL;
    IF linked <> expected THEN
        RAISE EXCEPTION 'bank transaction % is matched but its live payments add up to % instead of %',
            transaction, linked, expected USING ERRCODE = 'BM001';
    END IF;
END;
$$;

CREATE FUNCTION bank_transactions_balance_check() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM bank_transaction_balance(NEW.id);
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER bank_transactions_balance_check
    AFTER INSERT OR UPDATE OF status ON bank_transactions
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION bank_transactions_balance_check();

CREATE FUNCTION bank_matches_balance_check() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM bank_transaction_balance(NEW.transaction_id);
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER bank_matches_balance_check
    AFTER INSERT ON bank_matches
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION bank_matches_balance_check();

CREATE FUNCTION payments_balance_check() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    transaction uuid;
BEGIN
    FOR transaction IN SELECT transaction_id FROM bank_matches WHERE payment_id = NEW.id LOOP
        PERFORM bank_transaction_balance(transaction);
    END LOOP;
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER payments_balance_check
    AFTER UPDATE OF voided_at ON payments
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION payments_balance_check();

CREATE OR REPLACE FUNCTION document_lines_locked(document uuid, inserting boolean) RETURNS boolean
LANGUAGE sql STABLE AS $$
    SELECT EXISTS (
        SELECT 1 FROM documents d
        WHERE d.id = document AND d.status <> 'draft'
    )
$$;

CREATE OR REPLACE FUNCTION documents_chronology_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.status = 'draft' AND NEW.status <> 'draft' AND NEW.status <> 'imported' AND EXISTS (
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

ALTER TABLE documents DROP CONSTRAINT documents_credit_note_relation_check;

CREATE FUNCTION documents_credit_note_relation_check() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM documents d
        WHERE d.id = NEW.id AND d.kind = 'credit_note' AND d.status <> 'imported'
          AND d.relation IS DISTINCT FROM 'credits'
    ) THEN
        RAISE EXCEPTION 'new row for relation "documents" violates check constraint "documents_credit_note_relation_check"'
            USING ERRCODE = 'check_violation',
                  CONSTRAINT = 'documents_credit_note_relation_check',
                  TABLE = 'documents';
    END IF;
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER documents_credit_note_relation_check
    AFTER INSERT OR UPDATE ON documents
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION documents_credit_note_relation_check();

DROP TRIGGER document_lines_description_guard ON document_lines;

CREATE OR REPLACE FUNCTION document_lines_description_guard() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM document_lines l
        WHERE l.id = NEW.id AND char_length(l.description) < 1 AND NOT EXISTS (
            SELECT 1 FROM documents WHERE id = l.document_id AND status = 'imported'
        )
    ) THEN
        RAISE EXCEPTION 'new row for relation "document_lines" violates check constraint "document_lines_description_check"'
            USING ERRCODE = 'check_violation',
                  CONSTRAINT = 'document_lines_description_check',
                  TABLE = 'document_lines';
    END IF;
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER document_lines_description_guard
    AFTER INSERT OR UPDATE OF description, document_id ON document_lines
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION document_lines_description_guard();
