ALTER TABLE import_refs DROP CONSTRAINT import_refs_source_check;

ALTER TABLE import_refs
    ADD CONSTRAINT import_refs_source_check
        CHECK (source IN ('manual', 'rompslomp', 'rompslomp_xlsx'));

ALTER TABLE documents
    ADD COLUMN source_tax_exclusive numeric(14,2) NULL,
    ADD COLUMN source_vat_total numeric(14,2) NULL,
    ADD COLUMN source_payable numeric(14,2) NULL,
    ADD CONSTRAINT documents_source_totals_check
        CHECK ((source_tax_exclusive IS NULL AND source_vat_total IS NULL AND source_payable IS NULL)
            OR (source_tax_exclusive IS NOT NULL AND source_vat_total IS NOT NULL
                AND source_payable IS NOT NULL));

ALTER TABLE document_lines DROP CONSTRAINT document_lines_description_check;

ALTER TABLE document_lines
    ADD CONSTRAINT document_lines_description_check CHECK (char_length(description) <= 2000);

CREATE FUNCTION document_lines_description_guard() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    IF char_length(NEW.description) < 1 AND NOT EXISTS (
        SELECT 1 FROM documents WHERE id = NEW.document_id AND status = 'imported'
    ) THEN
        RAISE EXCEPTION 'new row for relation "document_lines" violates check constraint "document_lines_description_check"'
            USING ERRCODE = 'check_violation',
                  CONSTRAINT = 'document_lines_description_check',
                  TABLE = 'document_lines';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER document_lines_description_guard
    BEFORE INSERT OR UPDATE OF description, document_id ON document_lines
    FOR EACH ROW EXECUTE FUNCTION document_lines_description_guard();
