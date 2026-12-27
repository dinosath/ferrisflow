use crate::app_state::AppState;
use ferrisflow_core::services::{
    plugins::{MenuItem, PluginResponse},
    public::Visibility,
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    routing::get,
};
use serde::Deserialize;
use serde_json::Value;

type ApiResult<T> = Result<T, (StatusCode, Json<Value>)>;
fn core_error(e: ferrisflow_core::CoreError) -> (StatusCode, Json<Value>) {
    let (status, body) = crate::error::api_error(e);
    (status, body)
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/plugins", get(list_plugins).post(create_plugin))
        .route("/api/plugins/import", axum::routing::post(import_plugin_url))
        .route("/api/plugins/menu-items", get(list_menu_items))
        .route(
            "/api/plugins/{uid}/views/{view_id}/config",
            axum::routing::put(update_plugin_view_config),
        )
        .route("/api/plugins/{uid}", get(read_plugin).put(update_plugin).delete(delete_plugin))
        .route("/api/plugins/{uid}/enabled", axum::routing::put(set_enabled))
        .route("/api/plugins/{uid}/visibility", axum::routing::put(set_visibility))
}

async fn update_plugin_view_config(
    State(state): State<AppState>, Path((uid, view_id)): Path<(String, String)>,
    Json(patch): Json<Value>,
) -> ApiResult<Json<Value>> {
    state.plugins().update_view_config(&uid, &view_id, patch).await.map(Json).map_err(core_error)
}

async fn list_plugins(State(state): State<AppState>) -> ApiResult<Json<Vec<PluginResponse>>> {
    Ok(Json(state.plugins().list().await.map_err(core_error)?))
}
async fn create_plugin(
    State(state): State<AppState>, Json(input): Json<Value>,
) -> ApiResult<impl IntoResponse> {
    let plugin = state.plugins().install(input).await.map_err(core_error)?;
    Ok((StatusCode::CREATED, Json(plugin)))
}
async fn import_plugin_url(
    State(state): State<AppState>, Json(input): Json<ImportUrl>,
) -> ApiResult<impl IntoResponse> {
    let plugin = state.plugins().import_url(&input.url).await.map_err(core_error)?;
    Ok((StatusCode::CREATED, Json(plugin)))
}
#[derive(Deserialize)]
struct ImportUrl {
    url: String,
}
async fn read_plugin(
    State(state): State<AppState>, Path(uid): Path<String>,
) -> ApiResult<Json<PluginResponse>> {
    Ok(Json(state.plugins().get(&uid).await.map_err(core_error)?))
}
async fn update_plugin(
    State(state): State<AppState>, Path(uid): Path<String>, Json(input): Json<Value>,
) -> ApiResult<Json<PluginResponse>> {
    Ok(Json(state.plugins().update(&uid, input).await.map_err(core_error)?))
}
async fn delete_plugin(
    State(state): State<AppState>, Path(uid): Path<String>,
) -> ApiResult<StatusCode> {
    state.plugins().delete(&uid).await.map_err(core_error)?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
struct EnabledInput {
    enabled: bool,
}
async fn set_enabled(
    State(state): State<AppState>, Path(uid): Path<String>, Json(input): Json<EnabledInput>,
) -> ApiResult<Json<PluginResponse>> {
    Ok(Json(state.plugins().set_enabled(&uid, input.enabled).await.map_err(core_error)?))
}

#[derive(Deserialize)]
struct VisibilityInput {
    visibility: String,
}
async fn set_visibility(
    State(state): State<AppState>, Path(uid): Path<String>, Json(input): Json<VisibilityInput>,
) -> ApiResult<Json<PluginResponse>> {
    let visibility = Visibility::parse(&input.visibility).ok_or_else(|| {
        core_error(ferrisflow_core::CoreError::Invalid("visibility must be 'public' or 'private'".to_owned()))
    })?;
    Ok(Json(state.plugins().set_visibility(&uid, visibility).await.map_err(core_error)?))
}

async fn list_menu_items(State(state): State<AppState>) -> ApiResult<Json<Vec<MenuItem>>> {
    Ok(Json(state.plugins().menu_items().await.map_err(core_error)?))
}
