//! In-process backend: calls the embedded core directly, so it works offline.

use crate::{
    ContentView, MenuItem, Plugin, PublicContent,
    DatabaseTables, TableImport, TableRecords,
    AiProvider, AiProviderDraft, AuthOptions, Backend, Credential, CredentialDraft, CredentialKind, EncryptionStatus, KeyRotation, Variable, VariableDraft, User, UserDraft, BackendError, BackendKind, BackendResult,
    ChatReply, ChatTurn, ErrorKind, Execution, ListQuery, NextRuns, Page, Principal, RunOutcome, Validation,
    DeletedWorkflow, PageAddress, Workflow, WorkflowDraft, WorkflowRevision, WorkflowSummary,
};
use async_trait::async_trait;
use ferrisflow_core::{
    Core, CoreError,
    models::workflow::{WorkflowCreate, WorkflowUpdate},
    services::{
        self,
        ai::{ProviderInput, WorkflowChatRequest},
        public::Visibility,
        secrets::{CredentialInput, VariableInput},
    },
    table_records::ImportRequest,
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
        CoreError::Invalid(_) | CoreError::InvalidWorkflow(_) | CoreError::Unprocessable(_) | CoreError::TooLarge(_) => {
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

    async fn public_content(&self) -> BackendResult<PublicContent> {
        self.on_core(|core| async move { convert(core.public().content().await?) }).await
    }

    async fn list_workflows(&self, query: &ListQuery) -> BackendResult<Page<Workflow>> {
        let query = services::ListQuery {
            page: query.page,
            page_size: query.page_size,
            search: query.search.clone(),
            sort: query.sort.clone(),
            order: query.order.clone(),
            source: query.source.clone(),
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

    async fn workflow_revisions(&self, id: i32) -> BackendResult<Vec<WorkflowRevision>> {
        self.on_core(move |core| async move { convert(core.workflows().revisions(id).await?) }).await
    }

    async fn workflow_revision(&self, id: i32, revision: i32) -> BackendResult<WorkflowRevision> {
        self.on_core(move |core| async move { convert(core.workflows().revision(id, revision).await?) }).await
    }

    async fn restore_workflow_revision(&self, id: i32, revision: i32) -> BackendResult<Workflow> {
        self.on_core(move |core| async move { convert(core.workflows().restore_revision(id, revision).await?) })
            .await
    }

    async fn deleted_workflows(&self) -> BackendResult<Vec<DeletedWorkflow>> {
        self.on_core(|core| async move { convert(core.workflows().deleted().await?) }).await
    }

    async fn recover_workflow(&self, id: i32) -> BackendResult<Workflow> {
        self.on_core(move |core| async move { convert(core.workflows().recover(id).await?) }).await
    }

    async fn purge_workflow(&self, id: i32) -> BackendResult<()> {
        self.on_core(move |core| async move { core.workflows().purge(id).await }).await
    }

    async fn validate_workflow(&self, definition_json: &str) -> BackendResult<Validation> {
        let definition = definition_json.to_owned();
        self.on_core(move |core| async move { convert(core.workflows().validate(&definition)) }).await
    }

    async fn run_workflow(&self, id: i32, input: Option<Value>) -> BackendResult<RunOutcome> {
        self.on_core(move |core| async move { convert(core.workflows().run_saved(id, input).await?) })
            .await
    }

    async fn workflow_summaries(&self) -> BackendResult<Vec<WorkflowSummary>> {
        self.on_core(|core| async move { convert(core.page_data().workflows().await?) }).await
    }

    async fn page_data(&self, page: &PageAddress, source: &str, context: &Value) -> BackendResult<Value> {
        let address = match page.clone() {
            PageAddress::Stored(id) => services::page_data::PageAddress::Stored(id),
            PageAddress::Plugin { uid, page } => services::page_data::PageAddress::Plugin { uid, page },
        };
        let (source, context) = (source.to_owned(), context.clone());
        let reply = self.on_core(move |core| async move { core.page_data().load(&address, &source, &context).await });
        crate::page_output(reply.await?)
    }

    async fn executions(&self) -> BackendResult<Vec<Execution>> {
        self.on_core(|core| async move { convert(core.workflows().executions().await?) }).await
    }

    async fn next_runs(&self, id: i32, count: usize) -> BackendResult<NextRuns> {
        self.on_core(move |core| async move { convert(core.workflows().next_runs(id, count).await?) }).await
    }

    async fn acknowledge_execution(&self, id: i32) -> BackendResult<()> {
        self.on_core(move |core| async move { core.workflows().acknowledge_execution(id).await.map(|_| ()) }).await
    }

    async fn unacknowledged_failures(&self) -> BackendResult<u64> {
        self.on_core(|core| async move { core.workflows().unacknowledged_failure_count().await }).await
    }

    async fn content_views(&self) -> BackendResult<Vec<ContentView>> {
        self.on_core(|core| async move { convert(core.content_views().list_all().await?) }).await
    }

    async fn content_view_document(&self, record_id: i32) -> BackendResult<Value> {
        self.on_core(move |core| async move { core.content_views().record(record_id).await }).await
    }

    async fn create_content_view(&self, content_type: &str, doc: &Value) -> BackendResult<()> {
        let (content_type, doc) = (content_type.to_owned(), doc.clone());
        self.on_core(move |core| async move {
            core.content_views().create(&content_type, doc).await.map(|_| ())
        })
        .await
    }

    async fn update_content_view(&self, content_type: &str, view_id: &str, doc: &Value) -> BackendResult<()> {
        let (content_type, view_id, doc) = (content_type.to_owned(), view_id.to_owned(), doc.clone());
        self.on_core(move |core| async move {
            core.content_views().update(&content_type, &view_id, doc).await.map(|_| ())
        })
        .await
    }

    async fn delete_content_view(&self, content_type: &str, view_id: &str) -> BackendResult<()> {
        let (content_type, view_id) = (content_type.to_owned(), view_id.to_owned());
        self.on_core(move |core| async move { core.content_views().delete(&content_type, &view_id).await }).await
    }

    async fn execute_content_view_workflow(
        &self, content_type: &str, view_id: &str, slot: &str, request: &Value,
    ) -> BackendResult<Value> {
        let (content_type, view_id, slot, request) =
            (content_type.to_owned(), view_id.to_owned(), slot.to_owned(), request.clone());
        self.on_core(move |core| async move {
            Ok(core.content_views().execute_workflow(&content_type, &view_id, &slot, request).await?)
        })
        .await
    }

    async fn plugins(&self) -> BackendResult<Vec<Plugin>> {
        self.on_core(|core| async move { convert(core.plugins().list().await?) }).await
    }

    async fn plugin(&self, uid: &str) -> BackendResult<Plugin> {
        let uid = uid.to_owned();
        self.on_core(move |core| async move { convert(core.plugins().get(&uid).await?) }).await
    }

    async fn set_plugin_enabled(&self, uid: &str, enabled: bool) -> BackendResult<Plugin> {
        let uid = uid.to_owned();
        self.on_core(move |core| async move { convert(core.plugins().set_enabled(&uid, enabled).await?) }).await
    }

    async fn set_plugin_public(&self, uid: &str, public: bool) -> BackendResult<Plugin> {
        let uid = uid.to_owned();
        let visibility = if public { Visibility::Public } else { Visibility::Private };
        self.on_core(move |core| async move { convert(core.plugins().set_visibility(&uid, visibility).await?) }).await
    }

    async fn delete_plugin(&self, uid: &str) -> BackendResult<()> {
        let uid = uid.to_owned();
        self.on_core(move |core| async move { core.plugins().delete(&uid).await }).await
    }

    async fn install_plugin(&self, package: &Value) -> BackendResult<Plugin> {
        let package = package.clone();
        self.on_core(move |core| async move { convert(core.plugins().install(package).await?) }).await
    }

    async fn import_plugin_url(&self, url: &str) -> BackendResult<Plugin> {
        let url = url.to_owned();
        self.on_core(move |core| async move { convert(core.plugins().import_url(&url).await?) }).await
    }

    async fn update_plugin(&self, uid: &str, package: &Value) -> BackendResult<Plugin> {
        let (uid, package) = (uid.to_owned(), package.clone());
        self.on_core(move |core| async move { convert(core.plugins().update(&uid, package).await?) }).await
    }

    async fn plugin_menu_items(&self) -> BackendResult<Vec<MenuItem>> {
        self.on_core(|core| async move { convert(core.plugins().menu_items().await?) }).await
    }

    async fn update_plugin_view_config(&self, uid: &str, view_id: &str, patch: &Value) -> BackendResult<Value> {
        let (uid, view_id, patch) = (uid.to_owned(), view_id.to_owned(), patch.clone());
        self.on_core(move |core| async move { Ok(core.plugins().update_view_config(&uid, &view_id, patch).await?) })
            .await
    }

    async fn api_call(&self, method: &str, path: &str, body: Option<&Value>) -> BackendResult<Value> {
        let (path, query) = match path.split_once('?') {
            Some((path, query)) => (path.to_owned(), Some(query.to_owned())),
            None => (path.to_owned(), None),
        };
        let (method, body) = (method.to_owned(), body.cloned().unwrap_or(Value::Null));
        self.on_core(move |core| async move {
            let call = ferrisflow_core::services::workflows::RestCall {
                method,
                path,
                query,
                headers: Default::default(),
                body,
            };
            Ok(core.workflows().call_rest(call).await?)
        })
        .await
    }

    async fn run_definition(&self, definition_json: &str, input: Option<Value>) -> BackendResult<RunOutcome> {
        let request = services::workflows::ExecuteRequest {
            definition_json: definition_json.to_owned(),
            input,
            workflow_id: None,
            workflow_name: None,
        };
        self.on_core(move |core| async move { convert(core.workflows().run(request).await?) }).await
    }

    async fn preference(&self, key: &str) -> BackendResult<Option<String>> {
        let key = key.to_owned();
        self.on_core(move |core| async move { core.preferences().get(&key).await }).await
    }

    async fn set_preference(&self, key: &str, value: &str) -> BackendResult<()> {
        let (key, value) = (key.to_owned(), value.to_owned());
        self.on_core(move |core| async move { core.preferences().set(&key, &value).await }).await
    }

    async fn database_tables(&self) -> BackendResult<DatabaseTables> {
        self.on_core(|core| async move { convert(core.workflows().database_tables().await?) }).await
    }

    async fn listen_for_database_event(&self, table: &str) -> BackendResult<Option<Value>> {
        let table = table.to_owned();
        self.on_core(move |core| async move {
            let body = core.workflows().listen_for_database_event(&table).await?;
            Ok((!body["event"].is_null()).then(|| body["event"].clone()))
        })
        .await
    }

    async fn table_records(&self, table: &str) -> BackendResult<TableRecords> {
        let table = table.to_owned();
        self.on_core(move |core| async move { convert(core.workflows().database_records(&table).await?) }).await
    }

    async fn all_table_records(&self, table: &str) -> BackendResult<TableRecords> {
        let table = table.to_owned();
        self.on_core(move |core| async move { convert(core.workflows().all_records(&table).await?) }).await
    }

    async fn delete_table_record(&self, table: &str, id: &str) -> BackendResult<()> {
        let (table, id) = (table.to_owned(), id.to_owned());
        self.on_core(move |core| async move { core.workflows().delete_record(&table, &id).await }).await
    }

    async fn import_table_records(&self, table: &str, rows: &[Value], replace: bool) -> BackendResult<TableImport> {
        let (table, rows) = (table.to_owned(), rows.to_vec());
        self.on_core(move |core| async move {
            let rows = serde_json::from_value(Value::Array(rows))
                .map_err(|error| CoreError::Invalid(format!("Each row must be an object keyed by column: {error}")))?;
            convert(core.workflows().import_records(&table, ImportRequest { rows, replace }).await?)
        })
        .await
    }

    async fn fetch_workflow_url(&self, url: &str) -> BackendResult<String> {
        let url = url.to_owned();
        self.on_core(move |core| async move { core.workflows().fetch_definition(&url).await }).await
    }

    async fn users(&self) -> BackendResult<Vec<User>> {
        self.on_core(|core| async move { convert(core.users().list().await?) }).await
    }

    async fn create_user(&self, draft: &UserDraft) -> BackendResult<User> {
        let input = user_input(draft);
        self.on_core(move |core| async move { convert(core.users().create(input).await?) }).await
    }

    async fn update_user(&self, id: i32, draft: &UserDraft) -> BackendResult<User> {
        let input = user_input(draft);
        self.on_core(move |core| async move { convert(core.users().update(id, input).await?) }).await
    }

    async fn delete_user(&self, id: i32) -> BackendResult<()> {
        self.on_core(move |core| async move { core.users().delete(id).await }).await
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

    async fn credential_kinds(&self) -> BackendResult<Vec<CredentialKind>> {
        self.on_core(|core| async move { convert(core.secrets().kinds()) }).await
    }

    async fn credentials(&self) -> BackendResult<Vec<Credential>> {
        self.on_core(|core| async move { convert(core.secrets().credentials().await?) }).await
    }

    async fn create_credential(&self, draft: &CredentialDraft) -> BackendResult<Credential> {
        let input = credential_input(draft);
        self.on_core(move |core| async move { convert(core.secrets().create_credential(input).await?) }).await
    }

    async fn update_credential(&self, id: i32, draft: &CredentialDraft) -> BackendResult<Credential> {
        let input = credential_input(draft);
        self.on_core(move |core| async move { convert(core.secrets().update_credential(id, input).await?) })
            .await
    }

    async fn delete_credential(&self, id: i32) -> BackendResult<()> {
        self.on_core(move |core| async move { core.secrets().delete_credential(id).await }).await
    }

    async fn refresh_credential(&self, id: i32) -> BackendResult<Credential> {
        self.on_core(move |core| async move { convert(core.secrets().refresh_credential(id).await?) }).await
    }

    async fn encryption_status(&self) -> BackendResult<EncryptionStatus> {
        self.on_core(|core| async move { convert(core.secrets().encryption_status()) }).await
    }

    async fn rotate_encryption_key(&self) -> BackendResult<KeyRotation> {
        self.on_core(|core| async move { convert(core.secrets().rotate_master_key().await?) }).await
    }

    async fn variables(&self) -> BackendResult<Vec<Variable>> {
        self.on_core(|core| async move { convert(core.secrets().variables().await?) }).await
    }

    async fn create_variable(&self, draft: &VariableDraft) -> BackendResult<Variable> {
        let input = variable_input(draft);
        self.on_core(move |core| async move { convert(core.secrets().create_variable(input).await?) }).await
    }

    async fn update_variable(&self, id: i32, draft: &VariableDraft) -> BackendResult<Variable> {
        let input = variable_input(draft);
        self.on_core(move |core| async move { convert(core.secrets().update_variable(id, input).await?) }).await
    }

    async fn delete_variable(&self, id: i32) -> BackendResult<()> {
        self.on_core(move |core| async move { core.secrets().delete_variable(id).await }).await
    }
}

fn workflow_input<T: DeserializeOwned>(draft: &WorkflowDraft) -> Result<T, CoreError> {
    convert(draft)
}

fn user_input(draft: &UserDraft) -> ferrisflow_core::services::users::UserInput {
    ferrisflow_core::services::users::UserInput {
        username: draft.username.clone(),
        email: draft.email.clone(),
        display_name: draft.display_name.clone(),
        password: draft.password.clone(),
    }
}

fn credential_input(draft: &CredentialDraft) -> CredentialInput {
    CredentialInput {
        name: draft.name.clone(),
        kind: draft.kind.clone(),
        description: draft.description.clone(),
        fields: draft.fields.clone(),
        scope: draft.scope.clone(),
        scope_target: draft.scope_target.clone(),
        labels: core_labels(&draft.labels),
    }
}

fn variable_input(draft: &VariableDraft) -> VariableInput {
    VariableInput {
        name: draft.name.clone(),
        value: draft.value.clone(),
        secret: draft.secret,
        description: draft.description.clone(),
        labels: core_labels(&draft.labels),
    }
}

fn core_labels(labels: &crate::Labels) -> ferrisflow_core::services::labels::Labels {
    ferrisflow_core::services::labels::Labels {
        tags: labels.tags.clone(),
        mime_types: labels.mime_types.clone(),
        schemas: labels.schemas.clone(),
        default_for: labels.default_for.clone(),
    }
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
