//! Versioned public route handlers and the Silicon Accounts webhook receiver.

pub mod accounts;
pub mod accounts_webhook;
pub mod destination;
pub mod health;
pub mod reports;
pub mod schedules;
pub mod sharing;
pub mod testing;

use axum::{
    Json,
    response::{IntoResponse as _, Response},
};

use crate::{api::ScopedState, error::AppError};

/// Lists the service's implemented API protocol and enabled features without touching the database.
pub async fn versions(ScopedState(state): ScopedState) -> Response {
    Json(serde_json::json!({
        "service": "silicon-remind",
        "current": 2,
        "supported": [2],
        "protocol": "https+json",
        "selection_header": "X-Remind-API-Version",
        "features": {
            "ting": state.ting.is_some(),
            "test_environments": state.tests.is_some(),
            "reports": state.reports_enabled
        },
        "versions": [
            {"version": 1, "status": "sunset", "sunset_at": null, "implemented": false},
            {"version": 2, "status": "active", "sunset_at": null, "implemented": true}
        ],
        "sunset_idle_days": 7,
        "policy": &*state.version_policy
    }))
    .into_response()
}

/// Stable JSON fallback for unknown routes.
pub async fn not_found() -> Response {
    AppError::NotFound.into_response()
}

/// Stable JSON fallback for unsupported methods on known routes.
pub async fn method_not_allowed() -> Response {
    AppError::MethodNotAllowed.into_response()
}

/// Maps a JSON body rejection: oversize bodies are 413, everything else 422.
pub(crate) fn map_json_rejection(rejection: &axum::extract::rejection::JsonRejection) -> AppError {
    if matches!(
        rejection,
        axum::extract::rejection::JsonRejection::BytesRejection(_)
    ) {
        AppError::PayloadTooLarge
    } else {
        AppError::Validation
    }
}

pub(crate) mod ting;
