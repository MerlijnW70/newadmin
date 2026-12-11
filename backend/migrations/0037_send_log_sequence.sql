ALTER TABLE peppol_transmissions ADD COLUMN seq bigint;

UPDATE peppol_transmissions t
SET seq = o.n
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS n FROM peppol_transmissions) o
WHERE t.id = o.id;

ALTER TABLE peppol_transmissions ALTER COLUMN seq SET NOT NULL;
ALTER TABLE peppol_transmissions ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('peppol_transmissions', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM peppol_transmissions;

DROP INDEX peppol_transmissions_document_idx;
CREATE UNIQUE INDEX peppol_transmissions_document_idx
    ON peppol_transmissions (tenant_id, document_id, seq DESC);

ALTER TABLE mail_messages ADD COLUMN seq bigint;

UPDATE mail_messages t
SET seq = o.n
FROM (SELECT id, row_number() OVER (ORDER BY created_at, id) AS n FROM mail_messages) o
WHERE t.id = o.id;

ALTER TABLE mail_messages ALTER COLUMN seq SET NOT NULL;
ALTER TABLE mail_messages ALTER COLUMN seq ADD GENERATED ALWAYS AS IDENTITY;

SELECT setval(pg_get_serial_sequence('mail_messages', 'seq'), COALESCE(MAX(seq), 0) + 1, false)
FROM mail_messages;

DROP INDEX mail_messages_document_idx;
CREATE UNIQUE INDEX mail_messages_document_idx
    ON mail_messages (tenant_id, document_id, seq DESC);
