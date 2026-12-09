//! Connection status and the Claude connection test.

use std::time::Duration;

use axum::Router;
use axum::routing::{get, post};

use super::{ApiResult, AppState, to_json};
use crate::connections::{self, Probe};

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/connections", get(get_connections))
        .route("/connections/claude/test", post(test_claude_connection))
}

/// Connection routes always answer 200: problems are part of the payload.
async fn get_connections() -> ApiResult {
    to_json(connections::status(&Probe::from_env()).await)
}

async fn test_claude_connection() -> ApiResult {
    to_json(connections::test_claude(&Probe::from_env(), Duration::from_secs(20)).await)
}
