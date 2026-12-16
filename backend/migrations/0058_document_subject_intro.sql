ALTER TABLE documents
    ADD COLUMN subject text NULL CHECK (char_length(subject) <= 200),
    ADD COLUMN intro text NULL CHECK (char_length(intro) <= 4000);
