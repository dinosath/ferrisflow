//! Workflow, execution and database-tooling endpoints. Business rules live in
//! `ferrisflow_core::services::workflows`; this module only speaks HTTP.

use crate::{
    app_state::AppState,
    error::{ApiError, api_error},
};
use axum::{
    Json,
    body::{Body, to_bytes},
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, HeaderValue, Request, StatusCode},
    response::IntoResponse,
    routing::{any, delete, get, post, put},
};
use ferrisflow_core::{
    models::workflow::{WorkflowCreate, WorkflowUpdate},
    services::{
        ListQuery,
        workflows::{ExecuteRequest, RestCall, workflow_endpoint_hosts as endpoint_hosts},
    },
    table_records::ImportRequest,
};
use serde::Deserialize;
use serde_json::{Value, json};

/// Largest request body a workflow-backed REST route accepts.
const MAX_ROUTE_BODY_BYTES: usize = 2 * 1024 * 1024;
/// Largest file of rows a table accepts at once.
const MAX_IMPORT_BYTES: usize = 32 * 1024 * 1024;


pub fn workflow_endpoint_hosts(definition_json: &str) -> Vec<String> {
    endpoint_hosts(definition_json)
}

async fn list(
    State(state): State<AppState>, Query(query): Query<ListQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let page = state.workflows().list(&query).await.map_err(api_error)?;
    let count = page.items.len() as u64;
    let end = if count == 0 { page.offset } else { page.offset + count - 1 };
    let mut headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(&format!("items {}-{}/{}", page.offset, end, page.total))
    {
        headers.insert("Content-Range", value);
    }
    headers.insert("Accept-Ranges", HeaderValue::from_static("items"));
    Ok((StatusCode::OK, headers, Json(page.items)))
}

/// Every active workflow without its definition, for choosing one.
async fn summaries(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    state.page_data().workflows().await.map(Json).map_err(api_error)
}

async fn create(
    State(state): State<AppState>, Json(input): Json<WorkflowCreate>,
) -> Result<impl IntoResponse, ApiError> {
    let created = state.workflows().create(input).await.map_err(api_error)?;
    Ok((StatusCode::CREATED, Json(created)))
}

async fn update(
    State(state): State<AppState>, Path(id): Path<i32>, Json(input): Json<WorkflowUpdate>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.workflows().update(id, input).await.map_err(api_error)?))
}

async fn remove(
    State(state): State<AppState>, Path(id): Path<i32>,
) -> Result<impl IntoResponse, ApiError> {
    state.workflows().delete(id).await.map_err(api_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn read_one(
    State(state): State<AppState>, Path(id): Path<i32>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.workflows().get(id).await.map_err(api_error)?))
}

/// A workflow's history, newest first, without the definitions.
async fn revisions(
    State(state): State<AppState>, Path(id): Path<i32>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.workflows().revisions(id).await.map_err(api_error)?))
}

async fn revision(
    State(state): State<AppState>, Path((id, revision)): Path<(i32, i32)>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.workflows().revision(id, revision).await.map_err(api_error)?))
}

async fn restore_revision(
    State(state): State<AppState>, Path((id, revision)): Path<(i32, i32)>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.workflows().restore_revision(id, revision).await.map_err(api_error)?))
}

async fn deleted(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.workflows().deleted().await.map_err(api_error)?))
}

async fn recover(
    State(state): State<AppState>, Path(id): Path<i32>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.workflows().recover(id).await.map_err(api_error)?))
}

/// Erase a deleted workflow's history, after which it cannot be recovered.
async fn purge(
    State(state): State<AppState>, Path(id): Path<i32>,
) -> Result<impl IntoResponse, ApiError> {
    state.workflows().purge(id).await.map_err(api_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct ValidateRequest {
    pub definition_json: String,
}

#[derive(Debug, Deserialize)]
pub struct RunSavedWorkflowRequest {
    pub workflow_id: i32,
    #[serde(default)]
    pub input: Option<Value>,
}

async fn list_executions(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.workflows().executions().await.map_err(api_error)?))
}

#[derive(Debug, Deserialize)]
struct NextRunsQuery {
    #[serde(default)]
    count: Option<usize>,
}

/// The next times a workflow's schedule fires. `count` defaults to 5 and is capped at 20.
async fn next_runs(
    State(state): State<AppState>, Path(id): Path<i32>, Query(query): Query<NextRunsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let count = query.count.unwrap_or(5).clamp(1, 20);
    Ok(Json(state.workflows().next_runs(id, count).await.map_err(api_error)?))
}

async fn acknowledge_execution(
    State(state): State<AppState>, Path(id): Path<i32>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.workflows().acknowledge_execution(id).await.map_err(api_error)?))
}

async fn unacknowledged_failures(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    let count = state.workflows().unacknowledged_failure_count().await.map_err(api_error)?;
    Ok(Json(json!({ "count": count })))
}

async fn execute_saved_workflow(
    State(state): State<AppState>, Json(request): Json<RunSavedWorkflowRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let run = state
        .workflows()
        .run_saved(request.workflow_id, request.input)
        .await
        .map_err(api_error)?;
    Ok(Json(run))
}

/// Validate an OWS document without persisting it.
async fn validate_ows(
    State(state): State<AppState>, Json(request): Json<ValidateRequest>,
) -> impl IntoResponse {
    Json(state.workflows().validate(&request.definition_json))
}

async fn execute_ows(
    State(state): State<AppState>, Json(request): Json<ExecuteRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.workflows().run(request).await.map_err(api_error)?))
}

async fn database_tables(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.workflows().database_tables().await.map_err(api_error)?))
}

#[derive(Deserialize)]
struct RecordsQuery {
    /// Every row, for an export, instead of the first ones.
    #[serde(default)]
    all: bool,
}

async fn database_records(
    State(state): State<AppState>, Path(table): Path<String>, Query(query): Query<RecordsQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let workflows = state.workflows();
    let records =
        if query.all { workflows.all_records(&table).await } else { workflows.database_records(&table).await };
    Ok(Json(records.map_err(api_error)?))
}

async fn import_database_records(
    State(state): State<AppState>, Path(table): Path<String>, Json(request): Json<ImportRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(state.workflows().import_records(&table, request).await.map_err(api_error)?))
}

#[derive(Deserialize)]
struct RecordQuery {
    /// The value of the record's primary key, or of its `id`.
    id: String,
}

async fn delete_database_record(
    State(state): State<AppState>, Path(table): Path<String>, Query(query): Query<RecordQuery>,
) -> Result<impl IntoResponse, ApiError> {
    state.workflows().delete_record(&table, &query.id).await.map_err(api_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct ListenForDatabaseEventRequest {
    pub table: String,
}

async fn listen_for_database_event(
    State(state): State<AppState>, Json(request): Json<ListenForDatabaseEventRequest>,
) -> Result<impl IntoResponse, ApiError> {
    Ok(Json(
        state.workflows().listen_for_database_event(&request.table).await.map_err(api_error)?,
    ))
}

/// Dispatch configured REST exposure routes to their saved workflow.
async fn dispatch_rest_api(
    State(state): State<AppState>, request: Request<Body>,
) -> Result<impl IntoResponse, ApiError> {
    let method = request.method().as_str().to_ascii_uppercase();
    let path = request.uri().path().to_owned();
    let query = request.uri().query().map(str::to_owned);
    // The request is recorded with the run, which others can read. What signed the caller in
    // to Ferrisflow stays out of it; an anonymous caller's headers are the workflow's own.
    let signed_in = request.extensions().get::<crate::auth::AuthPrincipal>().is_some();
    let headers = request
        .headers()
        .iter()
        .filter(|(name, _)| {
            !signed_in || !["authorization", "cookie", "proxy-authorization"].contains(&name.as_str())
        })
        .filter_map(|(name, value)| {
            value.to_str().ok().map(|value| (name.to_string(), Value::String(value.to_string())))
        })
        .collect::<serde_json::Map<_, _>>();
    let body = to_bytes(request.into_body(), MAX_ROUTE_BODY_BYTES).await.map_err(|error| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": format!("could not read request body: {error}")})),
        )
    })?;
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).into_owned()))
    };

    let run = state
        .workflows()
        .call_rest(RestCall { method, path, query, headers, body })
        .await
        .map_err(api_error)?;
    Ok(Json(run))
}

#[derive(serde::Deserialize)]
struct FetchRequest {
    url: String,
}

/// The text at an address, so apps that cannot fetch it themselves can import from it.
async fn fetch_definition(
    State(state): State<AppState>, Json(request): Json<FetchRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let contents = state.workflows().fetch_definition(&request.url).await.map_err(api_error)?;
    Ok(Json(serde_json::json!({ "contents": contents })))
}

pub fn routes() -> axum::Router<AppState> {
    axum::Router::new()
        .route("/api/workflows", get(list).post(create))
        .route("/api/workflows/summaries", get(summaries))
        .route("/api/workflows/validate", post(validate_ows))
        .route("/api/workflows/fetch", post(fetch_definition))
        .route("/api/database/tables", get(database_tables))
        .route(
            "/api/database/tables/{table}/records",
            get(database_records)
                .delete(delete_database_record)
                .merge(post(import_database_records).layer(DefaultBodyLimit::max(MAX_IMPORT_BYTES))),
        )
        .route("/api/database/events/listen", post(listen_for_database_event))
        .route("/api/workflows/execute", post(execute_ows))
        .route("/api/executions", get(list_executions).post(execute_saved_workflow))
        .route("/api/executions/unacknowledged-failures", get(unacknowledged_failures))
        .route("/api/executions/{id}/acknowledge", put(acknowledge_execution))
        .route("/api/workflows/{id}", get(read_one).put(update).delete(remove))
        .route("/api/workflows/{id}/next-runs", get(next_runs))
        .route("/api/workflows/{id}/revisions", get(revisions))
        .route("/api/workflows/{id}/revisions/{revision}", get(revision))
        .route("/api/workflows/{id}/revisions/{revision}/restore", post(restore_revision))
        .route("/api/workflows/deleted", get(deleted))
        .route("/api/workflows/deleted/{id}", delete(purge))
        .route("/api/workflows/deleted/{id}/recover", post(recover))
        // Custom workflow routes stay inside the API namespace so this catch-all
        // can coexist with the static web client fallback.
        .route("/api/{*path}", any(dispatch_rest_api))
}
