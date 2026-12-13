use db::Db;
use kernel::{AppError, AppResult};

use crate::AppState;

impl AppState {
    pub fn db(&self) -> AppResult<&Db> {
        self.db.as_ref().ok_or(AppError::Unavailable)
    }
}
