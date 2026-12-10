ALTER TABLE organizations
    ADD COLUMN legal_name text CHECK (char_length(legal_name) BETWEEN 1 AND 200),
    ADD COLUMN street text CHECK (char_length(street) <= 200),
    ADD COLUMN postal_code text CHECK (char_length(postal_code) <= 20),
    ADD COLUMN city text CHECK (char_length(city) <= 100),
    ADD COLUMN country_code text NOT NULL DEFAULT 'NL' CHECK (country_code ~ '^[A-Z]{2}$'),
    ADD COLUMN vat_number text,
    ADD COLUMN coc_number text,
    ADD COLUMN iban text,
    ADD COLUMN bic text CHECK (bic ~ '^[A-Z0-9]{8}([A-Z0-9]{3})?$'),
    ADD COLUMN email citext,
    ADD COLUMN phone text CHECK (char_length(phone) <= 40),
    ADD COLUMN website text CHECK (char_length(website) <= 200),
    ADD COLUMN profile_version integer NOT NULL DEFAULT 1;
