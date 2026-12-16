//! Maps core errors onto HTTP responses.

use axum::{Json, http::StatusCode};
use ferrisflow_core::CoreError;
use serde_json::{Value, json};

/// The JSON error shape every REST handler returns.
pub type ApiError = (StatusCode, Json<Value>);

/// Convert a [`CoreError`] to an HTTP status and `{ "error": ... }` body.
pub fn api_error(error: CoreError) -> ApiError {
    let status = match &error {
        CoreError::NotFound(_) => StatusCode::NOT_FOUND,
        CoreError::Invalid(_) => StatusCode::BAD_REQUEST,
        CoreError::InvalidWorkflow(_) | CoreError::Unprocessable(_) => {
            StatusCode::UNPROCESSABLE_ENTITY
        }
        CoreError::TooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
        CoreError::Forbidden(_) => StatusCode::FORBIDDEN,
        CoreError::Conflict(_) => StatusCode::CONFLICT,
        CoreError::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
        CoreError::Upstream(_) => StatusCode::BAD_GATEWAY,
        CoreError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    let body = match &error {
        CoreError::InvalidWorkflow(message) => {
            json!({ "error": message, "code": "invalid_ows_definition" })
        }
        other => json!({ "error": other.to_string() }),
    };
    (status, Json(body))
}
