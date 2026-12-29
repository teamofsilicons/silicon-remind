//! Unauthenticated operational health endpoints.
//!
//! `/healthz` and `/health` answer a plain `"ok"` without exposing versions, counts, or addresses.
//! `/readyz` checks only Remind's main database and says `"unavailable"` as soon as the copy is
//! stopping or cannot serve.

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse as _, Response},
};

use crate::{api::ApiState, infrastructure::postgres};

/// Process liveness; does not contact dependencies.
pub async fn live() -> &'static str {
    "ok"
}

/// For a pod: asks only Remind's own database, so that a slow neighbour or a missing test
/// database never takes every copy out, and says no as soon as this copy is stopping.
pub async fn can_serve(State(state): State<ApiState>) -> Response {
    if state.stopping.is_stopping() {
        return (StatusCode::SERVICE_UNAVAILABLE, "unavailable").into_response();
    }
    match postgres::health_check(state.repository.pool()).await {
        Ok(()) => (StatusCode::OK, "ok").into_response(),
        Err(_) => (StatusCode::SERVICE_UNAVAILABLE, "unavailable").into_response(),
    }
}
