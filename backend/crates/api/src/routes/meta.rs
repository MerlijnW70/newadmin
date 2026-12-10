use axum::Json;
use axum::extract::State;
use serde_json::{Value, json};

use crate::AppState;

pub async fn meta(State(state): State<AppState>) -> Json<Value> {
    Json(json!({
        "name": state.identity.name,
        "slug": state.identity.slug,
        "version": env!("CARGO_PKG_VERSION"),
    }))
}
