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
