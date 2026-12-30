use crate::{app_state::AppState, error::api_error};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::get,
};
use ferrisflow_core::services::page_data::PageAddress;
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
        .route("/api/content-views/{record_id}/data/{source}", get(load_page_data))
        .route("/api/plugins/{uid}/pages/{page}/data/{source}", get(load_plugin_page_data))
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

/// What a page's data sources may use: its parameters and state, as JSON in `context`.
#[derive(Default, serde::Deserialize)]
pub struct PageContext {
    #[serde(default)]
    context: String,
}

impl PageContext {
    pub fn value(&self) -> Value {
        serde_json::from_str(&self.context).unwrap_or_default()
    }
}

async fn load_page_data(
    State(state): State<AppState>, Path((record_id, source)): Path<(i32, String)>, Query(context): Query<PageContext>,
) -> ApiResult<Json<Value>> {
    let data = state.page_data().load(&PageAddress::Stored(record_id), &source, &context.value()).await;
    data.map(Json).map_err(api_error)
}

async fn load_plugin_page_data(
    State(state): State<AppState>, Path((uid, page, source)): Path<(String, String, String)>,
    Query(context): Query<PageContext>,
) -> ApiResult<Json<Value>> {
    let data = state.page_data().load(&PageAddress::Plugin { uid, page }, &source, &context.value()).await;
    data.map(Json).map_err(api_error)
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
