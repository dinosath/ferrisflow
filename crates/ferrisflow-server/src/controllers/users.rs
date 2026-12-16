use crate::{app_state::AppState, error::{ApiError, api_error}};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    routing::get,
};
use ferrisflow_core::services::users::{UserInput, UserResponse};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/users", get(list).post(create))
        .route("/api/users/{id}", get(read).put(update).delete(remove))
}

async fn list(State(state): State<AppState>) -> Result<Json<Vec<UserResponse>>, ApiError> {
    state.users().list().await.map(Json).map_err(api_error)
}

async fn read(State(state): State<AppState>, Path(id): Path<i32>) -> Result<Json<UserResponse>, ApiError> {
    state.users().get(id).await.map(Json).map_err(api_error)
}

async fn create(
    State(state): State<AppState>, Json(input): Json<UserInput>,
) -> Result<impl IntoResponse, ApiError> {
    let created = state.users().create(input).await.map_err(api_error)?;
    Ok((StatusCode::CREATED, Json(created)))
}

async fn update(
    State(state): State<AppState>, Path(id): Path<i32>, Json(input): Json<UserInput>,
) -> Result<Json<UserResponse>, ApiError> {
    state.users().update(id, input).await.map(Json).map_err(api_error)
}

async fn remove(State(state): State<AppState>, Path(id): Path<i32>) -> Result<StatusCode, ApiError> {
    state.users().delete(id).await.map_err(api_error)?;
    Ok(StatusCode::NO_CONTENT)
}
