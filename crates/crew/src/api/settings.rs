//! App settings.

use axum::Router;
use axum::body::Bytes;
use axum::routing::get;
use serde_json::Value;

use super::{ApiResult, AppState, Error, to_json};
use crate::error::coded;
use crate::settings;

pub(super) fn routes() -> Router<AppState> {
    Router::new().route("/settings", get(get_settings).put(put_settings))
}

async fn get_settings() -> ApiResult {
    to_json(settings::get())
}

/// Takes the raw body so malformed JSON is a 400 like every other invalid input (axum's `Json` gives 422).
async fn put_settings(body: Bytes) -> ApiResult {
    let patch: Value = serde_json::from_slice(&body)
        .map_err(|e| Error::from(coded("BAD_REQUEST", format!("invalid JSON body: {e}"))))?;
    to_json(settings::update(&patch)?)
}
