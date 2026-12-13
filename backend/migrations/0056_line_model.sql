ALTER TABLE document_lines
    ADD COLUMN details text NULL CHECK (char_length(details) BETWEEN 1 AND 4000),
    ADD COLUMN period_start date NULL,
    ADD COLUMN period_end date NULL,
    ADD COLUMN period_label text NULL CHECK (char_length(period_label) BETWEEN 1 AND 60),
    ADD COLUMN tier_mode text NOT NULL DEFAULT 'unit' CHECK (tier_mode IN ('unit', 'package')),
    ADD CONSTRAINT document_lines_period_order
        CHECK (period_end IS NULL OR (period_start IS NOT NULL AND period_end >= period_start)),
    ADD CONSTRAINT document_lines_period_label_dated
        CHECK (period_label IS NULL OR period_start IS NOT NULL),
    ADD CONSTRAINT document_lines_discount_plain
        CHECK (kind <> 'discount' OR (tier_mode = 'unit' AND period_start IS NULL));
