//! The seam between Ferrisflow's views and wherever its data lives.
//!
//! Views talk to a [`Backend`]. The web app plugs in [`HttpBackend`], which calls
//! the REST API. The desktop and mobile apps plug in `LocalBackend` (feature
//! `local`), which calls the embedded core directly and works offline.

mod error;
pub mod format;
pub mod meta;
mod http;
#[cfg(feature = "local")]
mod local;
mod remote;
pub mod transfer;
mod types;

pub use error::{BackendError, ErrorKind};
pub use http::HttpBackend;
pub use remote::Remote;
#[cfg(feature = "local")]
pub use local::LocalBackend;
pub use types::{
    AiProvider, AiProviderDraft, AuthOptions, ChatReply, ChatTurn, DatabaseTables, Execution, ExecutionStep,
    ListQuery, MenuItem, Page, Plugin, Principal, RunOutcome, TableRecords, Validation, Workflow, WorkflowDraft,
};

use async_trait::async_trait;
use serde_json::Value;

/// Result type returned by every backend call.
pub type BackendResult<T> = Result<T, BackendError>;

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

    async fn list_workflows(&self, query: &ListQuery) -> BackendResult<Page<Workflow>>;
    async fn workflow(&self, id: i32) -> BackendResult<Workflow>;
    async fn create_workflow(&self, draft: &WorkflowDraft) -> BackendResult<Workflow>;
    async fn update_workflow(&self, id: i32, draft: &WorkflowDraft) -> BackendResult<Workflow>;
    async fn delete_workflow(&self, id: i32) -> BackendResult<()>;
    async fn validate_workflow(&self, definition_json: &str) -> BackendResult<Validation>;
    async fn run_workflow(&self, id: i32, input: Option<Value>) -> BackendResult<RunOutcome>;

    async fn executions(&self) -> BackendResult<Vec<Execution>>;

    async fn plugins(&self) -> BackendResult<Vec<Plugin>>;
    async fn set_plugin_enabled(&self, uid: &str, enabled: bool) -> BackendResult<Plugin>;
    async fn delete_plugin(&self, uid: &str) -> BackendResult<()>;
    async fn plugin_menu_items(&self) -> BackendResult<Vec<MenuItem>>;

    async fn database_tables(&self) -> BackendResult<DatabaseTables>;
    async fn table_records(&self, table: &str) -> BackendResult<TableRecords>;

    async fn ai_providers(&self) -> BackendResult<Vec<AiProvider>>;
    async fn create_ai_provider(&self, draft: &AiProviderDraft) -> BackendResult<AiProvider>;
    async fn update_ai_provider(&self, id: i32, draft: &AiProviderDraft) -> BackendResult<AiProvider>;
    async fn delete_ai_provider(&self, id: i32) -> BackendResult<()>;
    async fn workflow_chat(
        &self, prompt: &str, definition_json: &str, history: &[ChatTurn],
    ) -> BackendResult<ChatReply>;
}
