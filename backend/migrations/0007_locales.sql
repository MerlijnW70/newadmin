ALTER TABLE users
    ADD COLUMN locale text NOT NULL DEFAULT 'nl' CHECK (locale IN ('nl', 'en'));

ALTER TABLE organizations
    ADD COLUMN default_locale text NOT NULL DEFAULT 'nl' CHECK (default_locale IN ('nl', 'en'));

ALTER TABLE clients
    ADD COLUMN document_locale text NOT NULL DEFAULT 'nl' CHECK (document_locale IN ('nl', 'en'));
