//! The seam between Ferrisflow's views and wherever its data lives.
//!
//! Views talk to a [`Backend`]. The web app plugs in [`HttpBackend`], which calls
//! the REST API. The desktop and mobile apps plug in `LocalBackend` (feature
//! `local`), which calls the embedded core directly and works offline.

mod error;
pub mod format;
pub mod history;
pub mod meta;
pub mod ows_canvas;
pub mod page_document;
pub mod page_inspector;
pub mod page_migration;
pub mod page_preview;
pub mod plugin_contents;
pub mod runs;
pub mod secrets;
pub mod tables;
pub mod design;
pub mod theme_palette;
mod http;
#[cfg(feature = "local")]
mod local;
mod remote;
pub mod transfer;
pub mod content_transfer;
pub mod table_file;
mod types;

pub use error::{BackendError, ErrorKind, plain_message};
pub use http::HttpBackend;
pub use remote::Remote;
#[cfg(feature = "local")]
pub use local::LocalBackend;
pub use types::{
    AiProvider, AiProviderDraft, AuthOptions, ChatReply, Credential, CredentialDraft, CredentialField,
    CredentialFieldType, CredentialKind, EncryptionStatus, KeyRotation, Variable, VariableDraft, ChatTurn, ContentView, Labels, DatabaseTables, Execution,
    ExecutionStep, ListQuery, MenuItem, NextRuns, Page, PageAddress, Plugin, Principal, PublicContent, PublicWorkflow, RunOutcome, TableImport, TableRecords, User, UserDraft, Validation, Workflow, WorkflowDraft, WorkflowRevision, WorkflowSummary, DeletedWorkflow,
};

use async_trait::async_trait;
use serde_json::Value;

/// Result type returned by every backend call.
pub type BackendResult<T> = Result<T, BackendError>;

/// The output in the reply to loading a page's data, or why there is none.
fn page_output(mut reply: Value) -> BackendResult<Value> {
    if reply["success"] == true {
        return Ok(reply["output"].take());
    }
    let message = reply["error"].as_str().unwrap_or("The workflow failed.");
    Err(BackendError::new(ErrorKind::Failed, message))
}

/// Where a backend keeps its data, which decides what the UI offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendKind {
    /// Data lives on this device; there is no sign-in and no network needed.
    Local,
    /// Data lives on a server and requires a session.
    Remote,
}

/// Everything the views need. One implementation per data location.
///
/// Futures are not `Send`: GPUI runs views on its own single-threaded executor,
/// and the browser has no threads to send to.
#[async_trait(?Send)]
pub trait Backend {
    fn kind(&self) -> BackendKind;

    /// The signed-in user, or `None` when a sign-in is needed.
    async fn session(&self) -> BackendResult<Option<Principal>>;
    async fn auth_options(&self) -> BackendResult<AuthOptions>;
    async fn sign_in(&self, username: &str, password: &str) -> BackendResult<Principal>;
    async fn sign_out(&self) -> BackendResult<()>;
    /// What someone can open without signing in. Empty when nothing is public.
    async fn public_content(&self) -> BackendResult<PublicContent>;

    async fn list_workflows(&self, query: &ListQuery) -> BackendResult<Page<Workflow>>;
    async fn workflow(&self, id: i32) -> BackendResult<Workflow>;
    async fn create_workflow(&self, draft: &WorkflowDraft) -> BackendResult<Workflow>;
    async fn update_workflow(&self, id: i32, draft: &WorkflowDraft) -> BackendResult<Workflow>;
    async fn delete_workflow(&self, id: i32) -> BackendResult<()>;
    /// A workflow's history, newest first, without definitions.
    async fn workflow_revisions(&self, id: i32) -> BackendResult<Vec<WorkflowRevision>>;
    /// One entry of the history with its definition.
    async fn workflow_revision(&self, id: i32, revision: i32) -> BackendResult<WorkflowRevision>;
    /// Makes an earlier revision the current one. The history keeps what it replaced.
    async fn restore_workflow_revision(&self, id: i32, revision: i32) -> BackendResult<Workflow>;
    /// Deleted workflows that can be recovered, the latest deletion first.
    async fn deleted_workflows(&self) -> BackendResult<Vec<DeletedWorkflow>>;
    /// Brings a deleted workflow back under its old id, inactive.
    async fn recover_workflow(&self, id: i32) -> BackendResult<Workflow>;
    /// Erases a deleted workflow's history, after which it cannot be recovered.
    async fn purge_workflow(&self, id: i32) -> BackendResult<()>;
    /// The text at an HTTPS address, fetched with the same guards as plugin imports.
    async fn fetch_workflow_url(&self, url: &str) -> BackendResult<String>;
    async fn validate_workflow(&self, definition_json: &str) -> BackendResult<Validation>;
    async fn run_workflow(&self, id: i32, input: Option<Value>) -> BackendResult<RunOutcome>;
    /// Every active workflow without its definition, in one call.
    async fn workflow_summaries(&self) -> BackendResult<Vec<WorkflowSummary>>;
    /// Loads one data source of a stored page. `context` holds the page's `params` and `state`.
    async fn page_data(&self, page: &PageAddress, source: &str, context: &Value) -> BackendResult<Value>;
    /// Runs a definition without saving it as a workflow. The run is kept in the history.
    async fn run_definition(&self, definition_json: &str, input: Option<Value>) -> BackendResult<RunOutcome>;

    async fn executions(&self) -> BackendResult<Vec<Execution>>;
    /// The next `count` times a workflow's schedule fires.
    async fn next_runs(&self, id: i32, count: usize) -> BackendResult<NextRuns>;
    /// Marks a run as opened, so a failed one stops being pinned on Home.
    async fn acknowledge_execution(&self, id: i32) -> BackendResult<()>;
    /// How many failed runs nobody has opened yet.
    async fn unacknowledged_failures(&self) -> BackendResult<u64>;

    async fn content_views(&self) -> BackendResult<Vec<ContentView>>;
    /// The full stored document of one view, as the editor works on it.
    async fn content_view_document(&self, record_id: i32) -> BackendResult<Value>;
    /// Stores a new view under a content type. The config must carry its own `id`.
    async fn create_content_view(&self, content_type: &str, doc: &Value) -> BackendResult<()>;
    async fn update_content_view(&self, content_type: &str, view_id: &str, doc: &Value) -> BackendResult<()>;
    async fn delete_content_view(&self, content_type: &str, view_id: &str) -> BackendResult<()>;
    /// Runs the workflow a view references in one `slot` (`dataSource`, `onSubmit`,
    /// `component-<id>` or `pageAction`). The reply holds `success`, `execution`, `result` and `ui`.
    async fn execute_content_view_workflow(
        &self, content_type: &str, view_id: &str, slot: &str, request: &Value,
    ) -> BackendResult<Value>;

    async fn plugins(&self) -> BackendResult<Vec<Plugin>>;
    async fn plugin(&self, uid: &str) -> BackendResult<Plugin>;
    async fn set_plugin_enabled(&self, uid: &str, enabled: bool) -> BackendResult<Plugin>;
    /// Lets anyone view what the plugin shows, or only people who are signed in.
    async fn set_plugin_public(&self, uid: &str, public: bool) -> BackendResult<Plugin>;
    async fn delete_plugin(&self, uid: &str) -> BackendResult<()>;
    /// Installs a plugin from a package bundle (`manifest` plus optional `files`).
    async fn install_plugin(&self, package: &Value) -> BackendResult<Plugin>;
    /// Installs a plugin from an HTTPS URL that serves a package bundle.
    async fn import_plugin_url(&self, url: &str) -> BackendResult<Plugin>;
    /// Replaces an installed plugin with a new version of the same id.
    async fn update_plugin(&self, uid: &str, package: &Value) -> BackendResult<Plugin>;
    async fn plugin_menu_items(&self) -> BackendResult<Vec<MenuItem>>;
    /// Merges `patch` into the config of one plugin view, such as its list layout.
    async fn update_plugin_view_config(&self, uid: &str, view_id: &str, patch: &Value) -> BackendResult<Value>;
    /// A preference kept on this device, such as the sidebar width. `None` when never set.
    async fn preference(&self, key: &str) -> BackendResult<Option<String>>;
    async fn set_preference(&self, key: &str, value: &str) -> BackendResult<()>;
    /// The address a stored asset path (an image a page or record refers to) loads from.
    /// Absolute addresses and file paths come back unchanged.
    fn asset_url(&self, path: &str) -> String {
        path.to_owned()
    }

    /// Reads a REST path that a workflow exposes, which is where plugin data tables get their rows.
    async fn api_get(&self, path: &str) -> BackendResult<Value> {
        self.api_call("GET", path, None).await
    }
    /// Calls a REST path with any method. Content types and their records are reached this way.
    async fn api_call(&self, method: &str, path: &str, body: Option<&Value>) -> BackendResult<Value>;

    async fn database_tables(&self) -> BackendResult<DatabaseTables>;
    async fn table_records(&self, table: &str) -> BackendResult<TableRecords>;
    /// Every row of a table, where [`Backend::table_records`] stops after the first ones.
    async fn all_table_records(&self, table: &str) -> BackendResult<TableRecords>;
    /// Writes rows into a table: all of them, or none when one is refused. A stored row with the
    /// same `id` stays as it is unless `replace` is set.
    async fn import_table_records(&self, table: &str, rows: &[Value], replace: bool) -> BackendResult<TableImport>;
    /// Deletes one record by the value of [`TableRecords::key`]. Tables that Ferrisflow manages refuse.
    async fn delete_table_record(&self, table: &str, id: &str) -> BackendResult<()>;
    /// Waits a little for a change to a table. `None` when nothing changed in time.
    async fn listen_for_database_event(&self, table: &str) -> BackendResult<Option<Value>>;

    async fn users(&self) -> BackendResult<Vec<User>>;
    async fn create_user(&self, draft: &UserDraft) -> BackendResult<User>;
    async fn update_user(&self, id: i32, draft: &UserDraft) -> BackendResult<User>;
    async fn delete_user(&self, id: i32) -> BackendResult<()>;

    async fn ai_providers(&self) -> BackendResult<Vec<AiProvider>>;
    async fn create_ai_provider(&self, draft: &AiProviderDraft) -> BackendResult<AiProvider>;
    async fn update_ai_provider(&self, id: i32, draft: &AiProviderDraft) -> BackendResult<AiProvider>;
    async fn delete_ai_provider(&self, id: i32) -> BackendResult<()>;
    async fn workflow_chat(
        &self, prompt: &str, definition_json: &str, history: &[ChatTurn],
    ) -> BackendResult<ChatReply>;

    /// The kinds of credential and the fields each one has.
    async fn credential_kinds(&self) -> BackendResult<Vec<CredentialKind>>;
    async fn credentials(&self) -> BackendResult<Vec<Credential>>;
    async fn create_credential(&self, draft: &CredentialDraft) -> BackendResult<Credential>;
    async fn update_credential(&self, id: i32, draft: &CredentialDraft) -> BackendResult<Credential>;
    async fn delete_credential(&self, id: i32) -> BackendResult<()>;
    /// Renew an OAuth 2 credential's access token now.
    async fn refresh_credential(&self, id: i32) -> BackendResult<Credential>;

    /// Which master key is in use.
    async fn encryption_status(&self) -> BackendResult<EncryptionStatus>;
    /// Replace the master key and seal every stored secret under the new one.
    async fn rotate_encryption_key(&self) -> BackendResult<KeyRotation>;

    async fn variables(&self) -> BackendResult<Vec<Variable>>;
    async fn create_variable(&self, draft: &VariableDraft) -> BackendResult<Variable>;
    async fn update_variable(&self, id: i32, draft: &VariableDraft) -> BackendResult<Variable>;
    async fn delete_variable(&self, id: i32) -> BackendResult<()>;
}
