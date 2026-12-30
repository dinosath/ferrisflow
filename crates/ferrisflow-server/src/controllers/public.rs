//! Public content over HTTP, for people who are not signed in.
//!
//! `GET /api/public` lists what is public and is always open. For every other address the auth
//! middleware asks [`respond`] before it turns an unauthenticated read away. The normal handlers
//! never see such a request, so a new route is private until it is added here on purpose.

use super::content_views::PageContext;
use crate::app_state::AppState;
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{Query, State},
    http::{Method, Request, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use ferrisflow_core::{
    CoreError, CoreResult,
    services::{page_data::PageAddress, workflows::RestCall},
};
use serde_json::{Value, json};

/// Where the list of public content lives.
pub const CONTENT_PATH: &str = "/api/public";

/// Largest body read from a visitor: the filters, sort and page of one view.
const MAX_BODY_BYTES: usize = 64 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new().route(CONTENT_PATH, get(content))
}

async fn content(State(state): State<AppState>) -> Response {
    match state.public().content().await {
        Ok(content) => Json(content).into_response(),
        Err(error) => failed(error),
    }
}

/// Visitors learn that something went wrong, not what.
fn failed(error: CoreError) -> Response {
    tracing::warn!(%error, "could not load public content");
    (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": "This content could not be loaded." }))).into_response()
}

/// The answer for a visitor, or `None` when the request does not ask for public content.
pub async fn respond(core: &AppState, request: Request<Body>) -> Option<Response> {
    match answer(core, request).await {
        Ok(found) => found.map(|value| Json(value).into_response()),
        Err(error) => Some(failed(error)),
    }
}

/// The page's parameters and state, which a visitor's page sends along when it loads data.
fn page_context(request: &Request<Body>) -> Value {
    Query::<PageContext>::try_from_uri(request.uri()).map(|query| query.0.value()).unwrap_or_default()
}

async fn answer(core: &AppState, request: Request<Body>) -> CoreResult<Option<Value>> {
    let public = core.public();
    let path = request.uri().path().to_owned();
    let Some(rest) = path.strip_prefix("/api/") else { return Ok(None) };
    let parts: Vec<&str> = rest.split('/').collect();
    if request.method() == Method::POST {
        let ["content-types", uid, "views" | "pages", view, "workflows", slot, "execute"] = parts.as_slice() else {
            return Ok(None);
        };
        let Ok(body) = to_bytes(request.into_body(), MAX_BODY_BYTES).await else { return Ok(None) };
        let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
        return public.load_page_rows(uid, view, slot, &body).await;
    }
    if request.method() != Method::GET {
        return Ok(None);
    }
    match parts.as_slice() {
        ["plugins", uid] => public.plugin(uid).await,
        ["workflows", id] => match id.parse() {
            Ok(id) => public.workflow(id).await,
            Err(_) => Ok(None),
        },
        ["content-views" | "pages", id] => match id.parse() {
            Ok(id) => public.page(id).await,
            Err(_) => Ok(None),
        },
        ["content-views" | "pages", id, "data", source] => match id.parse() {
            Ok(id) => public.load_page_data(&PageAddress::Stored(id), source, &page_context(&request)).await,
            Err(_) => Ok(None),
        },
        ["plugins", uid, "pages", page, "data", source] => {
            let address = PageAddress::Plugin { uid: (*uid).to_owned(), page: (*page).to_owned() };
            public.load_page_data(&address, source, &page_context(&request)).await
        }
        ["content-type-registry"] => {
            let types = public.content_types().await?;
            Ok((!types.is_empty()).then(|| json!({ "success": true, "output": types })))
        }
        _ => {
            let headers = request
                .headers()
                .iter()
                // Credentials that did not work are of no use to a workflow.
                .filter(|(name, _)| {
                    ![header::AUTHORIZATION, header::COOKIE, header::PROXY_AUTHORIZATION].contains(*name)
                })
                .filter_map(|(name, value)| {
                    value.to_str().ok().map(|value| (name.to_string(), Value::String(value.to_owned())))
                })
                .collect();
            let query = request.uri().query().map(str::to_owned);
            public.call_rest(RestCall { method: "GET".to_owned(), path, query, headers, body: Value::Null }).await
        }
    }
}
