ALTER TABLE documents
    ADD COLUMN number text NULL,
    ADD COLUMN issue_date date NULL,
    ADD COLUMN due_date date NULL,
    ADD COLUMN valid_until date NULL,
    ADD COLUMN issued_at timestamptz NULL,
    ADD COLUMN seller jsonb NULL,
    ADD COLUMN buyer jsonb NULL;

ALTER TABLE documents DROP CONSTRAINT documents_status_check;

ALTER TABLE documents
    ADD CONSTRAINT documents_status_check
        CHECK (status IN ('draft', 'issued', 'sent', 'accepted', 'declined')),
    ADD CONSTRAINT documents_kind_status_check
        CHECK ((kind = 'invoice' AND status IN ('draft', 'issued'))
            OR (kind = 'quote' AND status IN ('draft', 'sent', 'accepted', 'declined'))),
    ADD CONSTRAINT documents_draft_consistency_check
        CHECK ((status = 'draft' AND number IS NULL AND issue_date IS NULL
                AND seller IS NULL AND buyer IS NULL)
            OR (status <> 'draft' AND number IS NOT NULL AND issue_date IS NOT NULL
                AND seller IS NOT NULL AND buyer IS NOT NULL));

CREATE UNIQUE INDEX documents_number_key ON documents (organization_id, kind, number)
    WHERE number IS NOT NULL;
