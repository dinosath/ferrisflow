//! Wire types shared by every backend. They match the REST API's JSON.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A saved workflow.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Workflow {
    pub id: i32,
    pub name: String,
    pub description: Option<String>,
    pub active: bool,
    pub version: i32,
    pub definition_json: String,
    pub created_at: String,
    pub last_updated: String,
}

/// The fields a person edits when saving a workflow.
#[derive(Default, Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct WorkflowDraft {
    pub name: String,
    pub description: Option<String>,
    pub active: bool,
    pub version: i32,
    pub definition_json: String,
}

impl WorkflowDraft {
    /// A starting point for a new workflow: a valid one-step OWS document.
    pub fn blank(name: impl Into<String>) -> Self {
        let name = name.into();
        let definition = serde_json::json!({
            "document": {
                "dsl": "1.0.0",
                "namespace": "default",
                "name": slug(&name),
                "version": "0.1.0"
            },
            "do": [{ "start": { "set": { "message": "Hello from Ferrisflow" } } }]
        });
        Self {
            name,
            description: None,
            active: false,
            version: 1,
            definition_json: serde_json::to_string_pretty(&definition).unwrap_or_default(),
        }
    }
}

fn slug(name: &str) -> String {
    let slug = name
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_owned();
    if slug.is_empty() { "workflow".to_owned() } else { slug }
}

/// One entry of a workflow's history: what the workflow was after a change.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct WorkflowRevision {
    pub workflow_id: i32,
    /// Counts up from 1 within one workflow.
    pub revision: i32,
    /// `existing`, `created`, `updated`, `restored`, `deleted` or `recovered`.
    pub change: String,
    #[serde(default)]
    pub restored_from: Option<i32>,
    pub recorded_at: String,
    pub name: String,
    pub description: Option<String>,
    pub active: bool,
    pub version: i32,
    /// The fields that differ from the revision before.
    #[serde(default)]
    pub changed: Vec<String>,
    /// Only there when the revision was asked for by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub definition_json: Option<String>,
}

/// A deleted workflow that can be recovered.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct DeletedWorkflow {
    pub id: i32,
    pub name: String,
    pub description: Option<String>,
    pub definition_json: String,
    pub deleted_at: String,
}

/// Pagination, search and sorting for list calls.
#[derive(Clone, Debug, Serialize, PartialEq, Deserialize)]
#[serde(default)]
pub struct ListQuery {
    pub page: u64,
    pub page_size: u64,
    pub search: Option<String>,
    pub sort: Option<String>,
    pub order: Option<String>,
    /// Only the workflows of the plugin with this ID, or with an empty one, those of no plugin.
    pub source: Option<String>,
}

impl Default for ListQuery {
    fn default() -> Self {
        Self { page: 1, page_size: 25, search: None, sort: None, order: None, source: None }
    }
}

/// One page of results plus the unpaged total.
#[derive(Clone, Debug, PartialEq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: u64,
}

/// Outcome of checking a workflow definition.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Validation {
    pub valid: bool,
    #[serde(default)]
    pub errors: Vec<ValidationIssue>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ValidationIssue {
    #[serde(default)]
    pub message: Option<String>,
}

impl Validation {
    /// The first problem, phrased for display.
    pub fn first_message(&self) -> Option<String> {
        self.errors.iter().find_map(|issue| issue.message.clone())
    }
}

/// Result of running a workflow.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct RunOutcome {
    pub success: bool,
    pub execution_id: String,
    pub status: String,
    pub duration_ms: i64,
    #[serde(default)]
    pub output: Option<Value>,
    #[serde(default)]
    pub error: Option<String>,
    /// What each step did, in order.
    #[serde(default)]
    pub logs: Vec<ExecutionStep>,
}

/// One step of an execution.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ExecutionStep {
    pub name: String,
    pub status: String,
    #[serde(default)]
    pub duration_ms: Option<i64>,
    #[serde(default)]
    pub input_json: Option<String>,
    #[serde(default)]
    pub output_json: Option<String>,
}

/// A stored execution.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Execution {
    pub id: i32,
    /// The identifier shown to people and used in links.
    #[serde(default)]
    pub execution_id: String,
    pub workflow_id: Option<i32>,
    pub workflow_name: String,
    pub status: String,
    pub started_at: String,
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<i64>,
    pub input_json: String,
    #[serde(default)]
    pub output_json: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub logs: Vec<ExecutionStep>,
    /// When someone opened this run. A failed run stays pinned on Home until then.
    #[serde(default)]
    pub acknowledged_at: Option<String>,
}

/// When a workflow's schedule fires next. `at` is RFC 3339 in UTC, soonest first.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct NextRuns {
    /// `every`, `after` or `cron`; `None` when the workflow has no schedule.
    #[serde(default)]
    pub trigger: Option<String>,
    #[serde(default)]
    pub at: Vec<String>,
}

/// A configured AI provider. The API key is never returned, only whether one is set.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct AiProvider {
    pub id: i32,
    pub name: String,
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub api_key_set: bool,
    pub active: bool,
}

/// Fields a person edits for an AI provider. Leave `api_key` empty to keep the stored key.
#[derive(Default, Clone, Debug, Serialize, PartialEq, Deserialize)]
#[serde(default)]
pub struct AiProviderDraft {
    pub name: String,
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    pub active: bool,
}

/// One message in a workflow assistant conversation.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct ChatTurn {
    pub role: String,
    pub content: String,
}

/// The assistant's answer, with a replacement definition when it changed the workflow.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ChatReply {
    pub reply: String,
    #[serde(default)]
    pub definition_json: Option<String>,
}

/// The signed-in user.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Principal {
    pub subject: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
}

impl Principal {
    /// The name to show for this user.
    pub fn display_name(&self) -> &str {
        self.username.as_deref().unwrap_or(&self.subject)
    }

    /// Whether this user can administer the workspace.
    pub fn is_admin(&self) -> bool {
        self.username.as_deref() == Some("admin") || self.scopes.iter().any(|scope| scope == "ferrisflow:admin")
    }
}

/// Sign-in methods the server offers.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct AuthOptions {
    pub oidc_enabled: bool,
    #[serde(default = "default_true")]
    pub internal_auth_enabled: bool,
}

fn default_true() -> bool {
    true
}

/// The tables of the connected database.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct DatabaseTables {
    /// `sqlite` or `postgres`.
    #[serde(default)]
    pub backend: String,
    #[serde(default)]
    pub tables: Vec<String>,
}

/// What importing rows into a table did, in rows.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct TableImport {
    pub added: usize,
    pub replaced: usize,
    /// Rows whose `id` was already stored, and which were left out.
    pub skipped: usize,
}

/// Column names and rows of one table. Each row is a JSON object keyed by column.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct TableRecords {
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub rows: Vec<Value>,
    /// The column that records are deleted by. `None` when they can't be deleted.
    #[serde(default)]
    pub key: Option<String>,
}

/// A content view (page or data view) as listed across content types.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentView {
    #[serde(default)]
    pub record_id: Option<i32>,
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(rename = "type", default)]
    pub view_type: String,
    /// The content type the view belongs to.
    pub source: String,
    #[serde(default)]
    pub is_default: bool,
}

/// An installed plugin.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Plugin {
    pub uid: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub manifest: Value,
    /// Bundle files by path, as stored with the package.
    #[serde(default)]
    pub files: Value,
    #[serde(default)]
    pub source_url: Option<String>,
    pub enabled: bool,
    /// `public` when anyone may view the plugin's pages, otherwise `private`.
    #[serde(default)]
    pub visibility: String,
}

impl Plugin {
    /// Whether people who are not signed in can view what the plugin shows.
    pub fn is_public(&self) -> bool {
        self.visibility == "public"
    }

    /// Built-in plugins ship with the app and cannot be disabled or removed.
    pub fn is_builtin(&self) -> bool {
        self.manifest["builtin"] == true
    }
}

/// What someone can open without signing in.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct PublicContent {
    #[serde(default)]
    pub menu_items: Vec<MenuItem>,
    #[serde(default)]
    pub pages: Vec<ContentView>,
    #[serde(default)]
    pub workflows: Vec<PublicWorkflow>,
}

impl PublicContent {
    pub fn is_empty(&self) -> bool {
        self.menu_items.is_empty() && self.pages.is_empty() && self.workflows.is_empty()
    }
}

/// A workflow anyone may read.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PublicWorkflow {
    pub id: i32,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// A sidebar entry contributed by a plugin.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct MenuItem {
    pub plugin_uid: String,
    pub plugin_name: String,
    pub label: String,
    pub path: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub position: usize,
}

/// An account. The password never comes back from the server.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct User {
    pub id: i32,
    pub username: String,
    #[serde(default)]
    pub email: Option<String>,
    pub display_name: String,
    pub created_at: String,
    pub updated_at: String,
}

/// What a person fills in for an account. Leave `password` empty to keep the current one.
#[derive(Default, Clone, Debug, Serialize, PartialEq, Deserialize)]
#[serde(default)]
pub struct UserDraft {
    pub username: String,
    pub email: Option<String>,
    pub display_name: String,
    pub password: Option<String>,
}

/// Where a page is stored, for loading its data.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PageAddress {
    /// A page someone made, by its record id.
    Stored(i32),
    /// A page a plugin brings.
    Plugin { uid: String, page: String },
}

/// What a page needs to know about a workflow to use it, without its definition.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowSummary {
    pub id: i32,
    /// The name people gave it.
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    pub namespace: String,
    pub name: String,
    pub version: String,
    /// The plugin that owns it.
    #[serde(default)]
    pub plugin: Option<String>,
    /// Whether pages may load data from it.
    pub loads: bool,
    #[serde(default)]
    pub input_schema: Option<serde_json::Value>,
}

impl WorkflowSummary {
    /// The reference a page keeps to this workflow. Any version of it will do.
    pub fn reference(&self) -> gpui_kit_json::WorkflowRef {
        let mut reference = gpui_kit_json::WorkflowRef::default();
        reference.namespace = self.namespace.as_str().into();
        reference.name = self.name.as_str().into();
        reference
    }

    /// The newest workflow a reference means.
    pub fn newest<'a>(all: &'a [Self], reference: &gpui_kit_json::WorkflowRef) -> Option<&'a Self> {
        let range = if reference.version.is_empty() { "*" } else { &*reference.version };
        let range = semver::VersionReq::parse(range).ok()?;
        all.iter()
            .filter(|workflow| *workflow.name == *reference.name && *workflow.namespace == *reference.namespace)
            .filter_map(|workflow| Some((semver::Version::parse(&workflow.version).ok()?, workflow)))
            .filter(|(version, _)| range.matches(version))
            .max_by(|(a, _), (b, _)| a.cmp(b))
            .map(|(_, workflow)| workflow)
    }
}

/// How a credential field is entered.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CredentialFieldType {
    Text,
    Number,
    Url,
    Choice,
}

/// One field of a kind of credential.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct CredentialField {
    pub name: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: CredentialFieldType,
    pub secret: bool,
    pub required: bool,
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub help: Option<String>,
    /// Kept by the server, such as a token's expiry; never entered by a person.
    #[serde(default)]
    pub internal: bool,
}

/// A kind of credential (API key, bearer token, OAuth 2, …) and the fields it has.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct CredentialKind {
    pub id: String,
    pub label: String,
    pub summary: String,
    pub primary: String,
    pub fields: Vec<CredentialField>,
    /// A server a workflow connects to. These are listed under Connections.
    #[serde(default)]
    pub connection: bool,
}

/// What tells connections and variables apart, and what each is the default for.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct Labels {
    pub tags: Vec<String>,
    pub mime_types: Vec<String>,
    pub schemas: Vec<String>,
    /// The slots this one is the default for, such as `sqlite` or `database`.
    pub default_for: Vec<String>,
}

/// A stored credential. Secret fields are never returned, only whether each one is set.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Credential {
    pub id: i32,
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub fields: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub secrets_set: Vec<String>,
    /// Where it may be used: `workspace`, `plugin`, `group` or `workflow`.
    #[serde(default = "workspace_scope")]
    pub scope: String,
    /// The plugin id, namespace, or `namespace/name` the scope names.
    #[serde(default)]
    pub scope_target: Option<String>,
    #[serde(default)]
    pub labels: Labels,
}

fn workspace_scope() -> String {
    "workspace".to_owned()
}

/// What a person enters for a credential. A secret field left empty keeps its stored value.
#[derive(Clone, Debug, Default, Serialize, PartialEq, Deserialize)]
#[serde(default)]
pub struct CredentialDraft {
    pub name: String,
    pub kind: String,
    pub description: Option<String>,
    pub fields: std::collections::BTreeMap<String, String>,
    /// `workspace` when empty.
    pub scope: Option<String>,
    pub scope_target: Option<String>,
    pub labels: Labels,
}

/// A workspace variable. A secret variable's value is never returned.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Variable {
    pub id: i32,
    pub name: String,
    #[serde(default)]
    pub value: Option<String>,
    pub secret: bool,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub labels: Labels,
}

/// What a person enters for a variable. An empty value keeps a secret as it is.
#[derive(Clone, Debug, Default, Serialize, PartialEq, Deserialize)]
#[serde(default)]
pub struct VariableDraft {
    pub name: String,
    pub value: Option<String>,
    pub secret: bool,
    pub description: Option<String>,
    pub labels: Labels,
}

/// Which master key encrypts stored secrets, and whether the app may replace it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct EncryptionStatus {
    /// Names the key without revealing it. `None` when there is no key.
    #[serde(default)]
    pub key_id: Option<String>,
    /// Keys values may still be sealed under while a rotation finishes.
    #[serde(default)]
    pub previous_keys: usize,
    #[serde(default)]
    pub can_rotate: bool,
    /// Why there is no key, when there is none.
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

/// What replacing the master key did.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct KeyRotation {
    pub key_id: String,
    pub resealed: u64,
}
