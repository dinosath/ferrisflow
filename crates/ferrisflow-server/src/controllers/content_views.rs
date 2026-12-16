use crate::{app_state::AppState, error::api_error};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::get,
};
use serde_json::Value;

type ApiResult<T> = Result<T, (StatusCode, Json<Value>)>;



pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/pages", get(list_all_views))
        .route(
            "/api/pages/{record_id}",
            get(read_view_record).put(update_view_record).delete(delete_view_record),
        )
        .route("/api/content-types/{uid}/pages", get(list_views).post(create_view))
        .route(
            "/api/content-types/{uid}/pages/{view_id}",
            get(read_view).put(update_view).delete(delete_view),
        )
        .route(
            "/api/content-types/{uid}/pages/{view_id}/workflows/{slot}/execute",
            axum::routing::post(execute_view_workflow),
        )
        .route("/api/content-views", get(list_all_views))
        .route(
            "/api/content-views/{record_id}",
            get(read_view_record).put(update_view_record).delete(delete_view_record),
        )
        .route("/api/content-types/{uid}/views", get(list_views).post(create_view))
        .route(
            "/api/content-types/{uid}/views/{view_id}",
            get(read_view).put(update_view).delete(delete_view),
        )
        .route(
            "/api/content-types/{uid}/views/{view_id}/workflows/{slot}/execute",
            axum::routing::post(execute_view_workflow),
        )
}

async fn list_views(
    State(state): State<AppState>, Path(uid): Path<String>,
) -> ApiResult<Json<Value>> {
    let views = state.content_views().list_for_type(&uid).await.map_err(api_error)?;
    Ok(Json(Value::Array(views)))
}

async fn list_all_views(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let views = state.content_views().list_all().await.map_err(api_error)?;
    Ok(Json(Value::Array(views)))
}

async fn read_view_record(
    State(state): State<AppState>, Path(record_id): Path<i32>,
) -> ApiResult<Json<Value>> {
    let doc = state.content_views().record(record_id).await.map_err(api_error)?;
    Ok(Json(doc))
}

async fn update_view_record(
    State(state): State<AppState>, Path(record_id): Path<i32>, Json(doc): Json<Value>,
) -> ApiResult<Json<Value>> {
    state.content_views().update_record(record_id, doc).await.map_err(api_error)?;
    Ok(Json(serde_json::json!({"recordId":record_id,"saved":true})))
}

async fn delete_view_record(
    State(state): State<AppState>, Path(record_id): Path<i32>,
) -> ApiResult<StatusCode> {
    state.content_views().delete_record(record_id).await.map_err(api_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn read_view(
    State(state): State<AppState>, Path((uid, view_id)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let doc = state.content_views().get(&uid, &view_id).await.map_err(api_error)?;
    Ok(Json(doc))
}

async fn create_view(
    State(state): State<AppState>, Path(uid): Path<String>, Json(input): Json<Value>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let saved = state.content_views().create(&uid, input).await.map_err(api_error)?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({"id":saved.id,"recordId":saved.record_id,"source":saved.source,"stored":true})),
    ))
}

async fn update_view(
    State(state): State<AppState>, Path((uid, view_id)): Path<(String, String)>,
    Json(doc): Json<Value>,
) -> ApiResult<Json<Value>> {
    state.content_views().update(&uid, &view_id, doc).await.map_err(api_error)?;
    Ok(Json(serde_json::json!({"id":view_id,"saved":true})))
}

async fn delete_view(
    State(state): State<AppState>, Path((uid, view_id)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    state.content_views().delete(&uid, &view_id).await.map_err(api_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn execute_view_workflow(
    State(state): State<AppState>, Path((uid, view_id, slot)): Path<(String, String, String)>,
    Json(request): Json<Value>,
) -> ApiResult<Json<Value>> {
    let response = state
        .content_views()
        .execute_workflow(&uid, &view_id, &slot, request)
        .await
        .map_err(api_error)?;
    Ok(Json(response))
}
