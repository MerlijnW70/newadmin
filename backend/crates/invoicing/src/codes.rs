use kernel::Code;

pub const ALREADY_CONVERTED: Code = Code::new("already_converted");
pub const UNKNOWN_LINE: Code = Code::new("unknown_line");
pub const QUANTITY_NOT_OFFERED: Code = Code::new("quantity_not_offered");
pub const DATE_BEFORE_LAST_ISSUED: Code = Code::new("date_before_last_issued");
pub const EXCEEDS_INVOICE: Code = Code::new("exceeds_invoice");
pub const EMPTY_DOCUMENT: Code = Code::new("empty_document");
pub const NEGATIVE_TOTAL: Code = Code::new("negative_total");
pub const POSITIVE_TOTAL: Code = Code::new("positive_total");
pub const CREDIT_VAT_GROUP_UNKNOWN: Code = Code::new("credit_vat_group_unknown");
pub const CREDIT_EXCEEDS_VAT_GROUP: Code = Code::new("credit_exceeds_vat_group");
pub const CREDIT_BEFORE_INVOICE: Code = Code::new("credit_before_invoice");
pub const SIGNER_NAME_REQUIRED: Code = Code::new("signer_name_required");
pub const SIGNER_NAME_TOO_LONG: Code = Code::new("signer_name_too_long");
pub const SIGNER_EMAIL_INVALID: Code = Code::new("signer_email_invalid");
pub const QUOTE_EXPIRED: Code = Code::new("quote_expired");
pub const CHOICES_DIFFER_FROM_ACCEPTANCE: Code = Code::new("choices_differ_from_acceptance");
