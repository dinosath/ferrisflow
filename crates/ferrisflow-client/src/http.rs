//! REST backend used by the web app (and by anything that talks to a server).

use crate::{
    ContentView, MenuItem, Plugin, PublicContent,
    DatabaseTables, TableImport, TableRecords,
    AiProvider, AiProviderDraft, AuthOptions, Backend, Credential, CredentialDraft, CredentialKind, EncryptionStatus, KeyRotation, Variable, VariableDraft, User, UserDraft, BackendError, BackendKind, BackendResult,
    ChatReply, ChatTurn, Execution, ErrorKind, ListQuery, NextRuns, Page, Principal, RunOutcome, Validation,
    DeletedWorkflow, PageAddress, Workflow, WorkflowDraft, WorkflowRevision, WorkflowSummary,
};
use async_trait::async_trait;
use base64::Engine as _;
use reqwest::{Method, RequestBuilder, Response, StatusCode, header::AUTHORIZATION};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::cell::RefCell;

const AUTH_STORAGE_KEY: &str = "ferrisflow.basic-auth";

/// Talks to the Ferrisflow REST API.
///
/// Built-in sign-in uses HTTP basic credentials kept for the browser session;
/// OIDC sessions are carried by the server's cookie and need nothing here.
pub struct HttpBackend {
    base_url: String,
    client: reqwest::Client,
    authorization: RefCell<Option<String>>,
}

impl HttpBackend {
    /// `base_url` is the server origin, for example `http://127.0.0.1:8080`. An empty
    /// string means "the page's own origin", which is what the web app wants.
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            client: reqwest::Client::new(),
            authorization: RefCell::new(stored_authorization()),
        }
    }

    /// The same server, seen with someone else's `Authorization` header. The connection pool
    /// is shared.
    pub fn with_authorization(&self, header: String) -> Self {
        Self { base_url: self.base_url.clone(), client: self.client.clone(), authorization: RefCell::new(Some(header)) }
    }

    /// Sends an OAuth access token with every request, for programs that already hold one.
    pub fn set_bearer_token(&self, token: &str) {
        *self.authorization.borrow_mut() = Some(format!("Bearer {token}"));
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let mut request = self.client.request(method, format!("{}{path}", self.base_url));
        if let Some(value) = self.authorization.borrow().as_deref() {
            request = request.header(AUTHORIZATION, value);
        }
        request
    }

    async fn send(&self, request: RequestBuilder) -> BackendResult<Response> {
        let response = request.send().await.map_err(|error| {
            BackendError::new(
                ErrorKind::Unreachable,
                format!("Couldn’t reach the server. Check your connection and try again. ({error})"),
            )
        })?;
        if response.status().is_success() {
            return Ok(response);
        }
        let status = response.status();
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        let message = body["error"].as_str().map(str::to_owned);
        Err(match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => BackendError::new(
                ErrorKind::Unauthorized,
                message.unwrap_or_else(|| "Sign in to continue.".to_owned()),
            ),
            StatusCode::NOT_FOUND => BackendError::new(
                ErrorKind::NotFound,
                message.unwrap_or_else(|| "That record no longer exists.".to_owned()),
            ),
            StatusCode::PAYLOAD_TOO_LARGE => BackendError::new(
                ErrorKind::Invalid,
                message.unwrap_or_else(|| "That is more than the server accepts at once. Split it into smaller files.".to_owned()),
            ),
            status if status.is_client_error() => BackendError::new(
                ErrorKind::Invalid,
                message.unwrap_or_else(|| format!("The server rejected the request ({status}).")),
            ),
            status => BackendError::new(
                ErrorKind::Failed,
                message.unwrap_or_else(|| format!("The server failed ({status}). Try again.")),
            ),
        })
    }

    async fn json<T: DeserializeOwned>(&self, request: RequestBuilder) -> BackendResult<T> {
        let response = self.send(request).await?;
        response.json::<T>().await.map_err(|error| {
            BackendError::new(ErrorKind::Failed, format!("The server sent an unreadable reply: {error}"))
        })
    }
}

#[derive(Deserialize)]
struct Data<T> {
    data: T,
}

/// Reads the total out of `Content-Range: items 0-24/130`.
fn total_from(response: &Response, fallback: usize) -> u64 {
    response
        .headers()
        .get("content-range")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.rsplit('/').next())
        .and_then(|total| total.parse().ok())
        .unwrap_or(fallback as u64)
}

#[async_trait(?Send)]
impl Backend for HttpBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Remote
    }

    async fn session(&self) -> BackendResult<Option<Principal>> {
        match self.json::<Principal>(self.request(Method::GET, "/api/auth/me")).await {
            Ok(principal) => Ok(Some(principal)),
            Err(error) if error.is_unauthorized() => Ok(None),
            // A server with password sign-in but no token validator answers
            // requests without credentials with 503. That still means "sign in".
            Err(error) => match self.auth_options().await {
                Ok(options) if options.internal_auth_enabled && self.authorization.borrow().is_none() => Ok(None),
                _ => Err(error),
            },
        }
    }

    async fn auth_options(&self) -> BackendResult<AuthOptions> {
        self.json(self.request(Method::GET, "/api/auth/config")).await
    }

    async fn sign_in(&self, username: &str, password: &str) -> BackendResult<Principal> {
        let encoded =
            base64::engine::general_purpose::STANDARD.encode(format!("{username}:{password}"));
        let header = format!("Basic {encoded}");
        let request = self
            .client
            .get(format!("{}/api/auth/me", self.base_url))
            .header(AUTHORIZATION, header.clone());
        let principal = match self.json::<Principal>(request).await {
            Ok(principal) => principal,
            Err(error) => {
                // Without a token validator the server answers bad credentials with 503.
                let rejected = error.is_unauthorized()
                    || (error.kind() == ErrorKind::Failed
                        && self.auth_options().await.is_ok_and(|options| options.internal_auth_enabled));
                return Err(if rejected {
                    BackendError::new(ErrorKind::Unauthorized, "Wrong username or password.")
                } else {
                    error
                });
            }
        };
        store_authorization(Some(&header));
        *self.authorization.borrow_mut() = Some(header);
        Ok(principal)
    }

    async fn sign_out(&self) -> BackendResult<()> {
        store_authorization(None);
        *self.authorization.borrow_mut() = None;
        Ok(())
    }

    async fn public_content(&self) -> BackendResult<PublicContent> {
        self.json(self.request(Method::GET, "/api/public")).await
    }

    async fn list_workflows(&self, query: &ListQuery) -> BackendResult<Page<Workflow>> {
        let response = self.send(self.request(Method::GET, "/api/workflows").query(query)).await?;
        let total = total_from(&response, 0);
        let items = response.json::<Vec<Workflow>>().await.map_err(|error| {
            BackendError::new(ErrorKind::Failed, format!("The server sent an unreadable reply: {error}"))
        })?;
        let total = if total == 0 { items.len() as u64 } else { total };
        Ok(Page { items, total })
    }

    async fn workflow(&self, id: i32) -> BackendResult<Workflow> {
        self.json(self.request(Method::GET, &format!("/api/workflows/{id}"))).await
    }

    async fn create_workflow(&self, draft: &WorkflowDraft) -> BackendResult<Workflow> {
        self.json(self.request(Method::POST, "/api/workflows").json(draft)).await
    }

    async fn update_workflow(&self, id: i32, draft: &WorkflowDraft) -> BackendResult<Workflow> {
        self.json(self.request(Method::PUT, &format!("/api/workflows/{id}")).json(draft)).await
    }

    async fn delete_workflow(&self, id: i32) -> BackendResult<()> {
        self.send(self.request(Method::DELETE, &format!("/api/workflows/{id}"))).await.map(|_| ())
    }

    async fn workflow_revisions(&self, id: i32) -> BackendResult<Vec<WorkflowRevision>> {
        self.json(self.request(Method::GET, &format!("/api/workflows/{id}/revisions"))).await
    }

    async fn workflow_revision(&self, id: i32, revision: i32) -> BackendResult<WorkflowRevision> {
        self.json(self.request(Method::GET, &format!("/api/workflows/{id}/revisions/{revision}"))).await
    }

    async fn restore_workflow_revision(&self, id: i32, revision: i32) -> BackendResult<Workflow> {
        self.json(self.request(Method::POST, &format!("/api/workflows/{id}/revisions/{revision}/restore"))).await
    }

    async fn deleted_workflows(&self) -> BackendResult<Vec<DeletedWorkflow>> {
        self.json(self.request(Method::GET, "/api/workflows/deleted")).await
    }

    async fn recover_workflow(&self, id: i32) -> BackendResult<Workflow> {
        self.json(self.request(Method::POST, &format!("/api/workflows/deleted/{id}/recover"))).await
    }

    async fn purge_workflow(&self, id: i32) -> BackendResult<()> {
        self.send(self.request(Method::DELETE, &format!("/api/workflows/deleted/{id}"))).await.map(|_| ())
    }

    async fn validate_workflow(&self, definition_json: &str) -> BackendResult<Validation> {
        self.json(
            self.request(Method::POST, "/api/workflows/validate")
                .json(&json!({ "definition_json": definition_json })),
        )
        .await
    }

    async fn run_workflow(&self, id: i32, input: Option<Value>) -> BackendResult<RunOutcome> {
        self.json(
            self.request(Method::POST, "/api/executions")
                .json(&json!({ "workflow_id": id, "input": input })),
        )
        .await
    }

    async fn workflow_summaries(&self) -> BackendResult<Vec<WorkflowSummary>> {
        self.json(self.request(Method::GET, "/api/workflows/summaries")).await
    }

    async fn page_data(&self, page: &PageAddress, source: &str, context: &Value) -> BackendResult<Value> {
        let path = match page {
            PageAddress::Stored(id) => format!("/api/content-views/{id}/data/{source}"),
            PageAddress::Plugin { uid, page } => format!("/api/plugins/{uid}/pages/{page}/data/{source}"),
        };
        let request = self.request(Method::GET, &path).query(&[("context", context.to_string())]);
        crate::page_output(self.json(request).await?)
    }

    async fn executions(&self) -> BackendResult<Vec<Execution>> {
        self.json(self.request(Method::GET, "/api/executions")).await
    }

    async fn next_runs(&self, id: i32, count: usize) -> BackendResult<NextRuns> {
        self.json(self.request(Method::GET, &format!("/api/workflows/{id}/next-runs?count={count}"))).await
    }

    async fn acknowledge_execution(&self, id: i32) -> BackendResult<()> {
        self.send(self.request(Method::PUT, &format!("/api/executions/{id}/acknowledge"))).await.map(|_| ())
    }

    async fn unacknowledged_failures(&self) -> BackendResult<u64> {
        let body: Value = self.json(self.request(Method::GET, "/api/executions/unacknowledged-failures")).await?;
        Ok(body.get("count").and_then(Value::as_u64).unwrap_or(0))
    }

    async fn content_views(&self) -> BackendResult<Vec<ContentView>> {
        self.json(self.request(Method::GET, "/api/content-views")).await
    }

    async fn content_view_document(&self, record_id: i32) -> BackendResult<Value> {
        self.json(self.request(Method::GET, &format!("/api/content-views/{record_id}"))).await
    }

    async fn create_content_view(&self, content_type: &str, doc: &Value) -> BackendResult<()> {
        self.send(self.request(Method::POST, &format!("/api/content-types/{content_type}/views")).json(doc))
            .await
            .map(|_| ())
    }

    async fn update_content_view(&self, content_type: &str, view_id: &str, doc: &Value) -> BackendResult<()> {
        self.send(
            self.request(Method::PUT, &format!("/api/content-types/{content_type}/views/{view_id}")).json(doc),
        )
        .await
        .map(|_| ())
    }

    async fn delete_content_view(&self, content_type: &str, view_id: &str) -> BackendResult<()> {
        self.send(self.request(Method::DELETE, &format!("/api/content-types/{content_type}/views/{view_id}")))
            .await
            .map(|_| ())
    }

    async fn execute_content_view_workflow(
        &self, content_type: &str, view_id: &str, slot: &str, request: &Value,
    ) -> BackendResult<Value> {
        let path = format!("/api/content-types/{content_type}/views/{view_id}/workflows/{slot}/execute");
        self.json(self.request(Method::POST, &path).json(request)).await
    }

    async fn plugins(&self) -> BackendResult<Vec<Plugin>> {
        self.json(self.request(Method::GET, "/api/plugins")).await
    }

    async fn plugin(&self, uid: &str) -> BackendResult<Plugin> {
        self.json(self.request(Method::GET, &format!("/api/plugins/{uid}"))).await
    }

    async fn set_plugin_enabled(&self, uid: &str, enabled: bool) -> BackendResult<Plugin> {
        self.json(
            self.request(Method::PUT, &format!("/api/plugins/{uid}/enabled"))
                .json(&serde_json::json!({ "enabled": enabled })),
        )
        .await
    }

    async fn set_plugin_public(&self, uid: &str, public: bool) -> BackendResult<Plugin> {
        let visibility = if public { "public" } else { "private" };
        self.json(
            self.request(Method::PUT, &format!("/api/plugins/{uid}/visibility")).json(&json!({ "visibility": visibility })),
        )
        .await
    }

    async fn delete_plugin(&self, uid: &str) -> BackendResult<()> {
        self.send(self.request(Method::DELETE, &format!("/api/plugins/{uid}"))).await.map(|_| ())
    }

    async fn install_plugin(&self, package: &Value) -> BackendResult<Plugin> {
        self.json(self.request(Method::POST, "/api/plugins").json(package)).await
    }

    async fn import_plugin_url(&self, url: &str) -> BackendResult<Plugin> {
        self.json(self.request(Method::POST, "/api/plugins/import").json(&json!({ "url": url }))).await
    }

    async fn update_plugin(&self, uid: &str, package: &Value) -> BackendResult<Plugin> {
        self.json(self.request(Method::PUT, &format!("/api/plugins/{uid}")).json(package)).await
    }

    async fn plugin_menu_items(&self) -> BackendResult<Vec<MenuItem>> {
        self.json(self.request(Method::GET, "/api/plugins/menu-items")).await
    }

    async fn update_plugin_view_config(&self, uid: &str, view_id: &str, patch: &Value) -> BackendResult<Value> {
        self.json(self.request(Method::PUT, &format!("/api/plugins/{uid}/views/{view_id}/config")).json(patch))
            .await
    }

    async fn api_call(&self, method: &str, path: &str, body: Option<&Value>) -> BackendResult<Value> {
        let method = Method::from_bytes(method.to_ascii_uppercase().as_bytes())
            .map_err(|_| BackendError::new(ErrorKind::Invalid, format!("`{method}` is not an HTTP method.")))?;
        let mut request = self.request(method, path);
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = self.send(request).await?;
        let text = response.text().await.map_err(|error| {
            BackendError::new(ErrorKind::Failed, format!("The server sent an unreadable reply: {error}"))
        })?;
        if text.is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }

    async fn run_definition(&self, definition_json: &str, input: Option<Value>) -> BackendResult<RunOutcome> {
        self.json(
            self.request(Method::POST, "/api/workflows/execute")
                .json(&json!({ "definition_json": definition_json, "input": input })),
        )
        .await
    }

    async fn preference(&self, key: &str) -> BackendResult<Option<String>> {
        Ok(browser_preference(key))
    }

    async fn set_preference(&self, key: &str, value: &str) -> BackendResult<()> {
        store_browser_preference(key, value);
        Ok(())
    }

    fn asset_url(&self, path: &str) -> String {
        // A root-relative path belongs to the server this app was loaded from.
        if path.starts_with('/') && !path.starts_with("//") {
            format!("{}{path}", self.base_url.trim_end_matches('/'))
        } else {
            path.to_owned()
        }
    }

    async fn database_tables(&self) -> BackendResult<DatabaseTables> {
        self.json(self.request(Method::GET, "/api/database/tables")).await
    }

    async fn table_records(&self, table: &str) -> BackendResult<TableRecords> {
        self.json(self.request(Method::GET, &format!("/api/database/tables/{table}/records"))).await
    }

    async fn all_table_records(&self, table: &str) -> BackendResult<TableRecords> {
        self.json(self.request(Method::GET, &format!("/api/database/tables/{table}/records?all=true"))).await
    }

    async fn delete_table_record(&self, table: &str, id: &str) -> BackendResult<()> {
        let request = self.request(Method::DELETE, &format!("/api/database/tables/{table}/records"));
        self.send(request.query(&[("id", id)])).await.map(|_| ())
    }

    async fn import_table_records(&self, table: &str, rows: &[Value], replace: bool) -> BackendResult<TableImport> {
        let request = self.request(Method::POST, &format!("/api/database/tables/{table}/records"));
        self.json(request.json(&json!({ "rows": rows, "replace": replace }))).await
    }

    async fn listen_for_database_event(&self, table: &str) -> BackendResult<Option<Value>> {
        let body: Value = self
            .json(self.request(Method::POST, "/api/database/events/listen").json(&json!({ "table": table })))
            .await?;
        Ok((!body["event"].is_null()).then(|| body["event"].clone()))
    }

    async fn fetch_workflow_url(&self, url: &str) -> BackendResult<String> {
        let reply = self
            .json::<Value>(self.request(Method::POST, "/api/workflows/fetch").json(&json!({ "url": url })))
            .await?;
        reply["contents"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| BackendError::new(ErrorKind::Failed, "The server sent an unreadable reply."))
    }

    async fn users(&self) -> BackendResult<Vec<User>> {
        self.json(self.request(Method::GET, "/api/users")).await
    }

    async fn create_user(&self, draft: &UserDraft) -> BackendResult<User> {
        self.json(self.request(Method::POST, "/api/users").json(draft)).await
    }

    async fn update_user(&self, id: i32, draft: &UserDraft) -> BackendResult<User> {
        self.json(self.request(Method::PUT, &format!("/api/users/{id}")).json(draft)).await
    }

    async fn delete_user(&self, id: i32) -> BackendResult<()> {
        self.send(self.request(Method::DELETE, &format!("/api/users/{id}"))).await.map(|_| ())
    }

    async fn ai_providers(&self) -> BackendResult<Vec<AiProvider>> {
        Ok(self.json::<Data<Vec<AiProvider>>>(self.request(Method::GET, "/api/ai/providers")).await?.data)
    }

    async fn create_ai_provider(&self, draft: &AiProviderDraft) -> BackendResult<AiProvider> {
        Ok(self
            .json::<Data<AiProvider>>(self.request(Method::POST, "/api/ai/providers").json(draft))
            .await?
            .data)
    }

    async fn update_ai_provider(&self, id: i32, draft: &AiProviderDraft) -> BackendResult<AiProvider> {
        Ok(self
            .json::<Data<AiProvider>>(
                self.request(Method::PUT, &format!("/api/ai/providers/{id}")).json(draft),
            )
            .await?
            .data)
    }

    async fn delete_ai_provider(&self, id: i32) -> BackendResult<()> {
        self.send(self.request(Method::DELETE, &format!("/api/ai/providers/{id}")))
            .await
            .map(|_| ())
    }

    async fn workflow_chat(
        &self, prompt: &str, definition_json: &str, history: &[ChatTurn],
    ) -> BackendResult<ChatReply> {
        self.json(self.request(Method::POST, "/api/ai/workflow-chat").json(&json!({
            "prompt": prompt,
            "definition_json": definition_json,
            "history": history,
        })))
        .await
    }

    async fn credential_kinds(&self) -> BackendResult<Vec<CredentialKind>> {
        Ok(self.json::<Data<Vec<CredentialKind>>>(self.request(Method::GET, "/api/credential-kinds")).await?.data)
    }

    async fn credentials(&self) -> BackendResult<Vec<Credential>> {
        Ok(self.json::<Data<Vec<Credential>>>(self.request(Method::GET, "/api/credentials")).await?.data)
    }

    async fn create_credential(&self, draft: &CredentialDraft) -> BackendResult<Credential> {
        Ok(self
            .json::<Data<Credential>>(self.request(Method::POST, "/api/credentials").json(draft))
            .await?
            .data)
    }

    async fn update_credential(&self, id: i32, draft: &CredentialDraft) -> BackendResult<Credential> {
        Ok(self
            .json::<Data<Credential>>(self.request(Method::PUT, &format!("/api/credentials/{id}")).json(draft))
            .await?
            .data)
    }

    async fn delete_credential(&self, id: i32) -> BackendResult<()> {
        self.send(self.request(Method::DELETE, &format!("/api/credentials/{id}"))).await.map(|_| ())
    }

    async fn refresh_credential(&self, id: i32) -> BackendResult<Credential> {
        Ok(self
            .json::<Data<Credential>>(self.request(Method::POST, &format!("/api/credentials/{id}/refresh")))
            .await?
            .data)
    }

    async fn encryption_status(&self) -> BackendResult<EncryptionStatus> {
        Ok(self.json::<Data<EncryptionStatus>>(self.request(Method::GET, "/api/encryption")).await?.data)
    }

    async fn rotate_encryption_key(&self) -> BackendResult<KeyRotation> {
        Ok(self.json::<Data<KeyRotation>>(self.request(Method::POST, "/api/encryption/rotate")).await?.data)
    }

    async fn variables(&self) -> BackendResult<Vec<Variable>> {
        Ok(self.json::<Data<Vec<Variable>>>(self.request(Method::GET, "/api/variables")).await?.data)
    }

    async fn create_variable(&self, draft: &VariableDraft) -> BackendResult<Variable> {
        Ok(self.json::<Data<Variable>>(self.request(Method::POST, "/api/variables").json(draft)).await?.data)
    }

    async fn update_variable(&self, id: i32, draft: &VariableDraft) -> BackendResult<Variable> {
        Ok(self
            .json::<Data<Variable>>(self.request(Method::PUT, &format!("/api/variables/{id}")).json(draft))
            .await?
            .data)
    }

    async fn delete_variable(&self, id: i32) -> BackendResult<()> {
        self.send(self.request(Method::DELETE, &format!("/api/variables/{id}"))).await.map(|_| ())
    }
}

/// Preferences live in the browser's local storage, under their own prefix.
#[cfg(target_arch = "wasm32")]
fn browser_preference(key: &str) -> Option<String> {
    web_sys::window()?.local_storage().ok()??.get_item(key).ok()?
}

#[cfg(target_arch = "wasm32")]
fn store_browser_preference(key: &str, value: &str) {
    if let Some(storage) = web_sys::window().and_then(|window| window.local_storage().ok().flatten()) {
        let _ = storage.set_item(key, value);
    }
}

/// Without a browser there is nowhere to keep them, so preferences are not remembered.
#[cfg(not(target_arch = "wasm32"))]
fn browser_preference(_key: &str) -> Option<String> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn store_browser_preference(_key: &str, _value: &str) {}

#[cfg(target_arch = "wasm32")]
fn session_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.session_storage().ok()?
}

#[cfg(target_arch = "wasm32")]
fn stored_authorization() -> Option<String> {
    session_storage()?.get_item(AUTH_STORAGE_KEY).ok()?
}

#[cfg(target_arch = "wasm32")]
fn store_authorization(value: Option<&str>) {
    if let Some(storage) = session_storage() {
        let _ = match value {
            Some(value) => storage.set_item(AUTH_STORAGE_KEY, value),
            None => storage.remove_item(AUTH_STORAGE_KEY),
        };
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn stored_authorization() -> Option<String> {
    let _ = AUTH_STORAGE_KEY;
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn store_authorization(_value: Option<&str>) {}
