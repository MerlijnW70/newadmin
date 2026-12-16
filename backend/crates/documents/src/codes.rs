use kernel::Code;

pub const NOT_EDITABLE: Code = Code::new("not_editable");
pub const INVALID_TRANSITION: Code = Code::new("invalid_transition");
pub const TOO_MANY_LINES: Code = Code::new("too_many_lines");
pub const DISCOUNT_MUST_BE_NEGATIVE: Code = Code::new("discount_must_be_negative");
pub const OPTIONAL_NOT_ALLOWED: Code = Code::new("optional_not_allowed");
pub const TIERS_NOT_ALLOWED: Code = Code::new("tiers_not_allowed");
pub const TOO_MANY_TIERS: Code = Code::new("too_many_tiers");
pub const TIERS_NOT_ASCENDING: Code = Code::new("tiers_not_ascending");
pub const UNKNOWN_CLIENT: Code = Code::new("unknown_client");
pub const CREDIT_NOTE_CLIENT: Code = Code::new("credit_note_client");
pub const PACKAGE_QUANTITY_NOT_A_TIER: Code = Code::new("package_quantity_not_a_tier");
pub const PACKAGE_NEEDS_TIERS: Code = Code::new("package_needs_tiers");
pub const PERIOD_END_BEFORE_START: Code = Code::new("period_end_before_start");
pub const PERIOD_LABEL_NEEDS_DATE: Code = Code::new("period_label_needs_date");
pub const PERIOD_NOT_ALLOWED: Code = Code::new("period_not_allowed");
pub const SUBJECT_SINGLE_LINE: Code = Code::new("subject_single_line");
