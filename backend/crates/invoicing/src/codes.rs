use kernel::Code;

pub const ALREADY_CONVERTED: Code = Code::new("already_converted");
pub const UNKNOWN_LINE: Code = Code::new("unknown_line");
pub const DATE_BEFORE_LAST_ISSUED: Code = Code::new("date_before_last_issued");
pub const EXCEEDS_INVOICE: Code = Code::new("exceeds_invoice");
pub const EMPTY_DOCUMENT: Code = Code::new("empty_document");
pub const NEGATIVE_TOTAL: Code = Code::new("negative_total");
pub const POSITIVE_TOTAL: Code = Code::new("positive_total");
