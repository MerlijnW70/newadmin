ALTER TABLE inbox_documents DROP CONSTRAINT inbox_documents_source_check;
ALTER TABLE inbox_documents DROP CONSTRAINT inbox_documents_status_check;
ALTER TABLE inbox_documents ALTER COLUMN raw DROP NOT NULL;

ALTER TABLE inbox_documents
    ADD COLUMN file bytea NULL,
    ADD COLUMN content_type text NULL CHECK (
        content_type IN ('application/xml', 'application/pdf', 'image/png', 'image/jpeg')
    ),
    ADD COLUMN file_name text NULL CHECK (char_length(file_name) BETWEEN 1 AND 200),
    ADD COLUMN uploaded_by uuid NULL REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE inbox_documents
    ADD CONSTRAINT inbox_documents_source_check CHECK (source IN ('peppol', 'upload')),
    ADD CONSTRAINT inbox_documents_status_check
        CHECK (status IN ('received', 'invalid', 'pending_extraction')),
    ADD CONSTRAINT inbox_documents_body_check CHECK ((raw IS NULL) <> (file IS NULL)),
    ADD CONSTRAINT inbox_documents_upload_check
        CHECK (source <> 'upload' OR (content_type IS NOT NULL AND file_name IS NOT NULL));
