use kernel::AppError;

pub fn inconsistent(detail: &str) -> AppError {
    AppError::Internal(format!("pdf_inconsistent: {detail}"))
}
