pub const DUPLICATE: &str = "duplicate_local";

pub fn top_level() -> AppError {
    AppError::Conflict {
        code: "shared_top_and_field",
        message: "Taken".into(),
    }
}

pub fn as_field() -> FieldError {
    FieldError {
        field: "slug".into(),
        code: "shared_top_and_field",
        message: "Taken".into(),
    }
}

pub fn local_wins() -> AppError {
    AppError::Conflict {
        code: DUPLICATE,
        message: "Message".into(),
    }
}
