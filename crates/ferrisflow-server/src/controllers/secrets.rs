//! Credentials and variables. Secret values go in and never come back out.

use crate::{
    app_state::AppState,
    error::{ApiError, api_error},
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post, put},
};
use ferrisflow_core::services::secrets::{CredentialInput, VariableInput};
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/credential-kinds", get(kinds))
        .route("/api/credentials", get(list_credentials).post(create_credential))
        .route("/api/credentials/{id}", put(update_credential).delete(delete_credential))
        .route("/api/credentials/{id}/refresh", post(refresh_credential))
        .route("/api/encryption", get(encryption))
        .route("/api/encryption/rotate", post(rotate_encryption))
        .route("/api/variables", get(list_variables).post(create_variable))
        .route("/api/variables/{id}", put(update_variable).delete(delete_variable))
}

async fn encryption(State(state): State<AppState>) -> Json<Value> {
    Json(json!({ "data": state.secrets().encryption_status() }))
}

async fn rotate_encryption(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({ "data": state.secrets().rotate_master_key().await.map_err(api_error)? })))
}

async fn kinds(State(state): State<AppState>) -> Json<Value> {
    Json(json!({ "data": state.secrets().kinds() }))
}

async fn list_credentials(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({ "data": state.secrets().credentials().await.map_err(api_error)? })))
}

async fn create_credential(
    State(state): State<AppState>, Json(input): Json<CredentialInput>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let created = state.secrets().create_credential(input).await.map_err(api_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "data": created }))))
}

async fn update_credential(
    State(state): State<AppState>, Path(id): Path<i32>, Json(input): Json<CredentialInput>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({ "data": state.secrets().update_credential(id, input).await.map_err(api_error)? })))
}

async fn delete_credential(State(state): State<AppState>, Path(id): Path<i32>) -> Result<StatusCode, ApiError> {
    state.secrets().delete_credential(id).await.map_err(api_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn refresh_credential(State(state): State<AppState>, Path(id): Path<i32>) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({ "data": state.secrets().refresh_credential(id).await.map_err(api_error)? })))
}

async fn list_variables(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({ "data": state.secrets().variables().await.map_err(api_error)? })))
}

async fn create_variable(
    State(state): State<AppState>, Json(input): Json<VariableInput>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let created = state.secrets().create_variable(input).await.map_err(api_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "data": created }))))
}

async fn update_variable(
    State(state): State<AppState>, Path(id): Path<i32>, Json(input): Json<VariableInput>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({ "data": state.secrets().update_variable(id, input).await.map_err(api_error)? })))
}

async fn delete_variable(State(state): State<AppState>, Path(id): Path<i32>) -> Result<StatusCode, ApiError> {
    state.secrets().delete_variable(id).await.map_err(api_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use ferrisflow_core::{Core, OpenOptions};
    use tower::ServiceExt as _;

    async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut request = Request::builder().method(method).uri(uri);
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        let response = app.clone().oneshot(request.body(body).unwrap()).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn app() -> Router {
        let path = std::env::temp_dir().join(format!("ferrisflow-server-secrets-{}.db", rand_suffix()));
        let _ = std::fs::remove_file(&path);
        let core = Core::open(OpenOptions::sqlite_file(&path)).await.expect("open core");
        routes().with_state(core)
    }

    fn rand_suffix() -> String {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        format!("{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }

    #[tokio::test]
    async fn a_credential_goes_in_with_its_secret_and_comes_out_without_it() {
        let app = app().await;
        let (status, kinds) = call(&app, "GET", "/api/credential-kinds", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(kinds["data"].as_array().unwrap().len(), 9);

        let (status, created) = call(
            &app,
            "POST",
            "/api/credentials",
            Some(json!({ "name": "github", "kind": "bearer", "fields": { "token": "ghp_supersecret" } })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        assert_eq!(created["data"]["secrets_set"], json!(["token"]));
        let id = created["data"]["id"].as_i64().unwrap();

        let (_, listed) = call(&app, "GET", "/api/credentials", None).await;
        assert!(!listed.to_string().contains("ghp_supersecret"), "{listed}");

        let (status, _) = call(&app, "DELETE", &format!("/api/credentials/{id}"), None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (status, _) = call(&app, "DELETE", &format!("/api/credentials/{id}"), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_credential_can_be_limited_to_a_group_over_rest() {
        let app = app().await;
        let body = json!({ "name": "crm", "kind": "bearer", "fields": { "token": "t" }, "scope": "group", "scope_target": "sales" });
        let (status, made) = call(&app, "POST", "/api/credentials", Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        assert_eq!((made["data"]["scope"].as_str(), made["data"]["scope_target"].as_str()), (Some("group"), Some("sales")));
        let bad = json!({ "name": "x", "kind": "bearer", "fields": { "token": "t" }, "scope": "workflow", "scope_target": "nope" });
        let (status, _) = call(&app, "POST", "/api/credentials", Some(bad)).await;
        assert!(status.is_client_error());
    }

    #[tokio::test]
    async fn the_key_status_is_served_and_a_key_in_a_file_can_be_rotated() {
        let app = app().await;
        let (status, body) = call(&app, "GET", "/api/encryption", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["data"]["can_rotate"], true, "{body}");
        let before = body["data"]["key_id"].as_str().unwrap().to_owned();
        let (status, rotated) = call(&app, "POST", "/api/encryption/rotate", None).await;
        assert_eq!(status, StatusCode::OK, "{rotated}");
        assert_ne!(rotated["data"]["key_id"].as_str().unwrap(), before);
        let (_, after) = call(&app, "GET", "/api/encryption", None).await;
        assert_eq!(after["data"]["key_id"], rotated["data"]["key_id"]);
        assert_eq!(after["data"]["previous_keys"], 1);
    }

    #[tokio::test]
    async fn bad_input_is_a_client_error_with_a_message() {
        let app = app().await;
        let (status, body) = call(
            &app,
            "POST",
            "/api/credentials",
            Some(json!({ "name": "no token", "kind": "bearer", "fields": {} })),
        )
        .await;
        assert!(status.is_client_error(), "{status} {body}");
        assert!(body.to_string().contains("Names start with a letter"), "{body}");
    }

    #[tokio::test]
    async fn a_secret_variable_never_comes_back_while_a_plain_one_does() {
        let app = app().await;
        for (name, secret, value) in [("token", true, "tok-123"), ("region", false, "eu")] {
            let (status, body) = call(
                &app,
                "POST",
                "/api/variables",
                Some(json!({ "name": name, "value": value, "secret": secret })),
            )
            .await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
        }
        let (_, listed) = call(&app, "GET", "/api/variables", None).await;
        assert!(!listed.to_string().contains("tok-123"), "{listed}");
        assert!(listed.to_string().contains("\"eu\""), "{listed}");
    }
}
