ALTER TABLE documents
    ADD COLUMN buyer_reference text NULL
        CHECK (char_length(buyer_reference) BETWEEN 1 AND 200);
