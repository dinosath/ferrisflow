//! AI provider settings and workflow assistant endpoints.

use crate::{
    app_state::AppState,
    error::{ApiError, api_error},
};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use ferrisflow_core::services::ai::{ProviderInput, WorkflowChatRequest, WorkflowChatResponse};
use serde_json::{Value, json};

pub async fn list_providers(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let providers = state.ai().list().await.map_err(api_error)?;
    Ok(Json(json!({ "data": providers })))
}

pub async fn create_provider(
    State(state): State<AppState>, Json(input): Json<ProviderInput>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let provider = state.ai().create(input).await.map_err(api_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "data": provider }))))
}

pub async fn update_provider(
    State(state): State<AppState>, Path(id): Path<i32>, Json(input): Json<ProviderInput>,
) -> Result<Json<Value>, ApiError> {
    let provider = state.ai().update(id, input).await.map_err(api_error)?;
    Ok(Json(json!({ "data": provider })))
}

pub async fn delete_provider(
    State(state): State<AppState>, Path(id): Path<i32>,
) -> Result<StatusCode, ApiError> {
    state.ai().delete(id).await.map_err(api_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn workflow_chat(
    State(state): State<AppState>, Json(request): Json<WorkflowChatRequest>,
) -> Result<Json<WorkflowChatResponse>, ApiError> {
    Ok(Json(state.ai().workflow_chat(request).await.map_err(api_error)?))
}
