//! In-process backend: calls the embedded core directly, so it works offline.

use crate::{
    MenuItem, Plugin,
    DatabaseTables, TableRecords,
    AiProvider, AiProviderDraft, AuthOptions, Backend, BackendError, BackendKind, BackendResult,
    ChatReply, ChatTurn, ErrorKind, Execution, ListQuery, Page, Principal, RunOutcome, Validation,
    Workflow, WorkflowDraft,
};
use async_trait::async_trait;
use ferrisflow_core::{
    Core, CoreError,
    models::workflow::{WorkflowCreate, WorkflowUpdate},
    services::{
        self,
        ai::{ProviderInput, WorkflowChatRequest},
    },
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::future::Future;

/// Runs the core on its own Tokio runtime, because SeaORM needs one and GPUI
/// brings its own executor.
pub struct LocalBackend {
    core: Core,
    runtime: tokio::runtime::Handle,
}

impl LocalBackend {
    /// `runtime` must outlive the backend; the app keeps the `Runtime` itself alive.
    pub fn new(core: Core, runtime: tokio::runtime::Handle) -> Self {
        Self { core, runtime }
    }

    /// Run `work` on the core's runtime and await it from any executor.
    async fn on_core<T, Fut>(&self, work: impl FnOnce(Core) -> Fut) -> BackendResult<T>
    where
        T: Send + 'static,
        Fut: Future<Output = Result<T, CoreError>> + Send + 'static,
    {
        let task = self.runtime.spawn(work(self.core.clone()));
        task.await
            .map_err(|error| BackendError::new(ErrorKind::Failed, format!("Background work stopped: {error}")))?
            .map_err(map_error)
    }
}

fn map_error(error: CoreError) -> BackendError {
    let kind = match &error {
        CoreError::NotFound(_) => ErrorKind::NotFound,
        CoreError::Invalid(_) | CoreError::InvalidWorkflow(_) | CoreError::Unprocessable(_) => {
            ErrorKind::Invalid
        }
        CoreError::Upstream(_) | CoreError::Unavailable(_) => ErrorKind::Unreachable,
        CoreError::Forbidden(_) | CoreError::Conflict(_) | CoreError::Internal(_) => ErrorKind::Failed,
    };
    BackendError::new(kind, error.to_string())
}

/// Convert between the core's types and the client's wire types. They share a JSON shape.
fn convert<T: DeserializeOwned>(value: impl Serialize) -> Result<T, CoreError> {
    serde_json::to_value(value)
        .and_then(serde_json::from_value)
        .map_err(|error| CoreError::Internal(format!("could not convert a record: {error}")))
}

#[async_trait(?Send)]
impl Backend for LocalBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Local
    }

    async fn session(&self) -> BackendResult<Option<Principal>> {
        Ok(Some(local_principal()))
    }

    async fn auth_options(&self) -> BackendResult<AuthOptions> {
        Ok(AuthOptions { oidc_enabled: false, internal_auth_enabled: false })
    }

    async fn sign_in(&self, _username: &str, _password: &str) -> BackendResult<Principal> {
        Ok(local_principal())
    }

    async fn sign_out(&self) -> BackendResult<()> {
        Ok(())
    }

    async fn list_workflows(&self, query: &ListQuery) -> BackendResult<Page<Workflow>> {
        let query = services::ListQuery {
            page: query.page,
            page_size: query.page_size,
            search: query.search.clone(),
            sort: query.sort.clone(),
            order: query.order.clone(),
        };
        self.on_core(move |core| async move {
            let page = core.workflows().list(&query).await?;
            Ok(Page { items: convert::<Vec<Workflow>>(page.items)?, total: page.total })
        })
        .await
    }

    async fn workflow(&self, id: i32) -> BackendResult<Workflow> {
        self.on_core(move |core| async move { convert(core.workflows().get(id).await?) }).await
    }

    async fn create_workflow(&self, draft: &WorkflowDraft) -> BackendResult<Workflow> {
        let input = workflow_input::<WorkflowCreate>(draft);
        self.on_core(move |core| async move { convert(core.workflows().create(input?).await?) }).await
    }

    async fn update_workflow(&self, id: i32, draft: &WorkflowDraft) -> BackendResult<Workflow> {
        let input = workflow_input::<WorkflowUpdate>(draft);
        self.on_core(move |core| async move { convert(core.workflows().update(id, input?).await?) })
            .await
    }

    async fn delete_workflow(&self, id: i32) -> BackendResult<()> {
        self.on_core(move |core| async move { core.workflows().delete(id).await }).await
    }

    async fn validate_workflow(&self, definition_json: &str) -> BackendResult<Validation> {
        let definition = definition_json.to_owned();
        self.on_core(move |core| async move { convert(core.workflows().validate(&definition)) }).await
    }

    async fn run_workflow(&self, id: i32, input: Option<Value>) -> BackendResult<RunOutcome> {
        self.on_core(move |core| async move { convert(core.workflows().run_saved(id, input).await?) })
            .await
    }

    async fn executions(&self) -> BackendResult<Vec<Execution>> {
        self.on_core(|core| async move { convert(core.workflows().executions().await?) }).await
    }

    async fn plugins(&self) -> BackendResult<Vec<Plugin>> {
        self.on_core(|core| async move { convert(core.plugins().list().await?) }).await
    }

    async fn set_plugin_enabled(&self, uid: &str, enabled: bool) -> BackendResult<Plugin> {
        let uid = uid.to_owned();
        self.on_core(move |core| async move { convert(core.plugins().set_enabled(&uid, enabled).await?) }).await
    }

    async fn delete_plugin(&self, uid: &str) -> BackendResult<()> {
        let uid = uid.to_owned();
        self.on_core(move |core| async move { core.plugins().delete(&uid).await }).await
    }

    async fn plugin_menu_items(&self) -> BackendResult<Vec<MenuItem>> {
        self.on_core(|core| async move { convert(core.plugins().menu_items().await?) }).await
    }

    async fn database_tables(&self) -> BackendResult<DatabaseTables> {
        self.on_core(|core| async move { convert(core.workflows().database_tables().await?) }).await
    }

    async fn table_records(&self, table: &str) -> BackendResult<TableRecords> {
        let table = table.to_owned();
        self.on_core(move |core| async move { convert(core.workflows().database_records(&table).await?) }).await
    }

    async fn ai_providers(&self) -> BackendResult<Vec<AiProvider>> {
        self.on_core(|core| async move { convert(core.ai().list().await?) }).await
    }

    async fn create_ai_provider(&self, draft: &AiProviderDraft) -> BackendResult<AiProvider> {
        let input = provider_input(draft);
        self.on_core(move |core| async move { convert(core.ai().create(input).await?) }).await
    }

    async fn update_ai_provider(&self, id: i32, draft: &AiProviderDraft) -> BackendResult<AiProvider> {
        let input = provider_input(draft);
        self.on_core(move |core| async move { convert(core.ai().update(id, input).await?) }).await
    }

    async fn delete_ai_provider(&self, id: i32) -> BackendResult<()> {
        self.on_core(move |core| async move { core.ai().delete(id).await }).await
    }

    async fn workflow_chat(
        &self, prompt: &str, definition_json: &str, history: &[ChatTurn],
    ) -> BackendResult<ChatReply> {
        let request = WorkflowChatRequest {
            prompt: prompt.to_owned(),
            definition_json: definition_json.to_owned(),
            history: history
                .iter()
                .map(|turn| services::ai::ChatTurn {
                    role: turn.role.clone(),
                    content: turn.content.clone(),
                })
                .collect(),
        };
        self.on_core(move |core| async move { convert(core.ai().workflow_chat(request).await?) }).await
    }
}

fn workflow_input<T: DeserializeOwned>(draft: &WorkflowDraft) -> Result<T, CoreError> {
    convert(draft)
}

fn provider_input(draft: &AiProviderDraft) -> ProviderInput {
    ProviderInput {
        name: draft.name.clone(),
        provider: draft.provider.clone(),
        base_url: draft.base_url.clone(),
        model: draft.model.clone(),
        api_key: draft.api_key.clone(),
        active: draft.active,
    }
}

/// Local apps have one user: whoever holds the device.
fn local_principal() -> Principal {
    Principal {
        subject: "local".to_owned(),
        username: Some("This device".to_owned()),
        scopes: Vec::new(),
    }
}
