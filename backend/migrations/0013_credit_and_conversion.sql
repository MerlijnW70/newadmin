ALTER TABLE documents DROP CONSTRAINT documents_kind_check;
ALTER TABLE documents DROP CONSTRAINT documents_kind_status_check;

ALTER TABLE documents
    ADD COLUMN related_document_id uuid NULL REFERENCES documents(id),
    ADD COLUMN relation text NULL CHECK (relation IN ('credits', 'converted_from'));

ALTER TABLE documents
    ADD CONSTRAINT documents_kind_check
        CHECK (kind IN ('quote', 'invoice', 'credit_note')),
    ADD CONSTRAINT documents_kind_status_check
        CHECK ((kind = 'invoice' AND status IN ('draft', 'issued'))
            OR (kind = 'quote' AND status IN ('draft', 'sent', 'accepted', 'declined'))
            OR (kind = 'credit_note' AND status IN ('draft', 'issued'))),
    ADD CONSTRAINT documents_relation_pair_check
        CHECK ((relation IS NULL) = (related_document_id IS NULL)),
    ADD CONSTRAINT documents_credit_note_relation_check
        CHECK (kind <> 'credit_note' OR relation IS NOT DISTINCT FROM 'credits');

CREATE UNIQUE INDEX documents_converted_once_key ON documents (related_document_id)
    WHERE relation = 'converted_from';

ALTER TABLE number_series DROP CONSTRAINT number_series_kind_check;

ALTER TABLE number_series
    ADD CONSTRAINT number_series_kind_check
        CHECK (kind IN ('invoice', 'quote', 'credit_note'));
