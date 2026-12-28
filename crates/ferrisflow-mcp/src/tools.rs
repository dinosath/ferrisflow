//! The tools: what each one is called, what it takes, and which backend call answers it.

use ferrisflow_client::{
    AiProviderDraft, Backend, BackendKind, ChatTurn, CredentialDraft, ListQuery, UserDraft, VariableDraft,
    Workflow, WorkflowDraft, design::DESIGN_PREFERENCE, plugin_contents::read_plugin_folder,
    theme_palette::THEME_PREFERENCE, transfer,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

/// What a tool does to the data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
    /// Removes or replaces something that cannot be brought back.
    Destructive,
}

/// The three levels of access the Ferrisflow API knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Read,
    Write,
    /// Credentials, variables, the master key and user accounts.
    Admin,
}

/// Mirrors what the server guards: the secrets and user routes are for administrators, and
/// anything sent as a POST needs write access even when it changes nothing.
fn scope_of(name: &str, access: Access) -> Scope {
    let administration = name.ends_with("_credential")
        || name.ends_with("_variable")
        || name.ends_with("_user")
        || name.ends_with("_encryption_key")
        || matches!(
            name,
            "list_credentials" | "list_credential_kinds" | "list_variables" | "list_users" | "get_encryption_status"
        );
    if administration {
        Scope::Admin
    } else if access != Access::Read || matches!(name, "validate_workflow" | "wait_for_database_event") {
        Scope::Write
    } else {
        Scope::Read
    }
}

#[derive(Clone, Debug)]
pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub access: Access,
    /// The scope a signed-in user needs to use it.
    pub scope: Scope,
    schema: Value,
}

impl Tool {
    /// Refuses arguments the tool does not take, so a misspelled one is not silently dropped,
    /// and calls that leave out a required one.
    pub(crate) fn check(&self, arguments: &Value) -> Result<(), String> {
        let given = arguments.as_object().ok_or("The arguments must be an object.")?;
        let properties = self.schema["properties"].as_object().into_iter().flatten();
        let known: Vec<&str> = properties.map(|(name, _)| name.as_str()).collect();
        if let Some(unknown) = given.keys().find(|name| !known.contains(&name.as_str())) {
            return Err(format!("`{unknown}` is not an argument of {}. It takes: {}.", self.name, known.join(", ")));
        }
        let required = self.schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str);
        match required.into_iter().find(|name| !given.contains_key(*name)) {
            Some(missing) => Err(format!("`{missing}` is required.")),
            None => Ok(()),
        }
    }

    /// The entry `tools/list` returns.
    pub fn describe(&self) -> Value {
        json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": self.schema,
            "annotations": {
                "readOnlyHint": self.access == Access::Read,
                "destructiveHint": self.access == Access::Destructive,
            },
        })
    }
}

/// An object schema. A property name ending in `!` is required.
fn object(properties: &[(&str, Value)]) -> Value {
    let mut map = Map::new();
    let mut required = Vec::new();
    for (name, schema) in properties {
        let plain = name.trim_end_matches('!');
        if plain.len() < name.len() {
            required.push(plain);
        }
        map.insert(plain.to_owned(), schema.clone());
    }
    json!({ "type": "object", "properties": map, "required": required, "additionalProperties": false })
}

/// Every tool, whether or not the server is read-only.
pub fn tools() -> Vec<Tool> {
    use Access::{Destructive, Read, Write};
    let text = || json!({ "type": "string" });
    let int = || json!({ "type": "integer" });
    let flag = || json!({ "type": "boolean" });
    let any = || json!({});
    let map = || json!({ "type": "object" });
    let strings = || json!({ "type": "object", "additionalProperties": { "type": "string" } });
    let id = || object(&[("id!", int())]);
    let uid = || object(&[("uid!", text())]);
    let none = || object(&[]);
    let definition = || json!({ "type": "string", "description": "An OWS document as JSON text." });
    let labels = || json!({
        "type": "object",
        "description": "tags, mime_types, schemas and default_for, each a list of strings.",
    });
    let workflow = |required: bool| {
        let (name, definition_json) = if required { ("name!", "definition_json!") } else { ("name", "definition_json") };
        vec![
            (name, text()), (definition_json, definition()), ("description", text()), ("active", flag()),
            ("version", int()),
        ]
    };
    let with_id = |mut fields: Vec<(&'static str, Value)>| {
        fields.insert(0, ("id!", int()));
        object(&fields)
    };
    let credential = || vec![
        ("name", text()), ("kind", text()), ("description", text()), ("fields", strings()),
        ("scope", json!({ "type": "string", "enum": ["workspace", "plugin", "group", "workflow"] })),
        ("scope_target", text()), ("labels", labels()),
    ];
    let variable = || vec![
        ("name", text()), ("value", text()), ("secret", flag()), ("description", text()), ("labels", labels()),
    ];
    let user = || vec![("username", text()), ("email", text()), ("display_name", text()), ("password", text())];
    let provider = || vec![
        ("name", text()), ("provider", text()), ("base_url", text()), ("model", text()), ("api_key", text()),
        ("active", flag()),
    ];
    let package = || vec![
        ("package", map()),
        ("path", json!({ "type": "string", "description": "A package JSON file or plugin folder on this machine." })),
    ];

    let list: Vec<(&'static str, Access, &'static str, Value)> = vec![
        ("session", Read, "Who the server acts as, and whether data is on this device or on a server.", none()),
        // Workflows
        ("list_workflows", Read, "List workflows without their definitions.", object(&[
            ("search", text()), ("page", int()), ("page_size", int()), ("sort", text()),
            ("order", json!({ "type": "string", "enum": ["asc", "desc"] })),
        ])),
        ("get_workflow", Read, "One workflow with its definition.", id()),
        ("create_workflow", Write, "Save a new workflow from an OWS definition.", object(&workflow(true))),
        ("update_workflow", Destructive, "Change a saved workflow. Omitted fields keep their value.", with_id(workflow(false))),
        ("delete_workflow", Destructive, "Delete a workflow. recover_workflow brings it back.", id()),
        ("list_workflow_revisions", Read, "A workflow's history, newest first: what changed and when.", id()),
        ("get_workflow_revision", Read, "One entry of a workflow's history with its definition.",
            object(&[("id!", int()), ("revision!", int())])),
        ("restore_workflow_revision", Destructive, "Make an earlier revision of a workflow the current one. The history keeps what it replaced.",
            object(&[("id!", int()), ("revision!", int())])),
        ("list_deleted_workflows", Read, "Deleted workflows that can be recovered, without their definitions.", none()),
        ("recover_workflow", Write, "Bring a deleted workflow back under its old id. It comes back inactive.", id()),
        ("purge_workflow", Destructive, "Erase a deleted workflow and its history for good.", id()),
        ("duplicate_workflow", Write, "Copy a workflow. The copy starts inactive.", id()),
        ("import_workflow", Write, "Save a workflow from OWS JSON or YAML, given as text or as an HTTPS URL.",
            object(&[("text", text()), ("url", text())])),
        ("export_workflow", Read, "A workflow's definition as JSON or YAML.", object(&[
            ("id!", int()), ("format", json!({ "type": "string", "enum": ["json", "yaml"] })),
        ])),
        ("validate_workflow", Read, "Check a definition without saving it.", object(&[("definition_json!", definition())])),
        ("run_workflow", Destructive, "Run a saved workflow. It does whatever its steps do.",
            object(&[("id!", int()), ("input", any())])),
        ("run_definition", Destructive, "Run a definition without saving it.",
            object(&[("definition_json!", definition()), ("input", any())])),
        ("next_runs", Read, "When a scheduled workflow fires next.", object(&[("id!", int()), ("count", int())])),
        ("workflow_assistant", Write, "Ask the configured AI provider about, or to change, a definition. Saves nothing.",
            object(&[("prompt!", text()), ("definition_json!", definition()), ("history", json!({
                "type": "array", "items": object(&[("role!", text()), ("content!", text())]),
            }))])),
        // Runs
        ("list_executions", Read, "Recent runs, newest first, without step logs.",
            object(&[("workflow_id", int()), ("status", text()), ("limit", int())])),
        ("get_execution", Read, "One run with its input, output and step log.", id()),
        ("count_unacknowledged_failures", Read, "How many failed runs nobody has opened.", none()),
        ("acknowledge_execution", Write, "Mark a run as seen.", id()),
        // Data
        ("read_data", Read, "Read content types (/api/content-type-registry[/{uid}]) and records (/api/content/{uid}[/{id}]).",
            object(&[("path!", text())])),
        ("call_api", Destructive, "Call a REST route: create, update and delete content types and records, or any route a workflow exposes.",
            object(&[
                ("method!", json!({ "type": "string", "enum": ["GET", "POST", "PUT", "PATCH", "DELETE"] })),
                ("path!", text()), ("body", any()),
            ])),
        ("list_database_tables", Read, "Tables of the connected database.", none()),
        ("get_table_records", Read, "Rows of one table.", object(&[("table!", text()), ("offset", int()), ("limit", int())])),
        ("wait_for_database_event", Read, "Wait a little for a change to a table.", object(&[("table!", text())])),
        // Pages and views
        ("list_views", Read, "Pages and data views of every content type.", none()),
        ("get_view", Read, "The stored document of a view.", object(&[("record_id!", int())])),
        ("create_view", Write, "Add a view to a content type. The document carries its own `id`.",
            object(&[("content_type!", text()), ("document!", map())])),
        ("update_view", Destructive, "Replace a view's document.",
            object(&[("content_type!", text()), ("view_id!", text()), ("document!", map())])),
        ("delete_view", Destructive, "Delete a view.", object(&[("content_type!", text()), ("view_id!", text())])),
        ("run_view_workflow", Destructive, "Run the workflow a view names in a slot (dataSource, onSubmit, component-<id>, pageAction).",
            object(&[("content_type!", text()), ("view_id!", text()), ("slot!", text()), ("request", any())])),
        // Plugins
        ("list_plugins", Read, "Installed plugins without their manifests.", none()),
        ("get_plugin", Read, "A plugin with its manifest and files.", uid()),
        ("list_plugin_menu_items", Read, "Navigation entries the plugins add.", none()),
        ("install_plugin", Write, "Install a plugin from a package object, a path, or an HTTPS url.", {
            let mut fields = package();
            fields.push(("url", text()));
            object(&fields)
        }),
        ("update_plugin", Destructive, "Replace an installed plugin with a new version of the same id.", {
            let mut fields = package();
            fields.insert(0, ("uid!", text()));
            object(&fields)
        }),
        ("set_plugin_enabled", Write, "Enable or disable a plugin.", object(&[("uid!", text()), ("enabled!", flag())])),
        ("set_plugin_public", Destructive, "Let anyone who can reach the server view what the plugin shows, without signing in (public: true), or only people who are signed in.", object(&[("uid!", text()), ("public!", flag())])),
        ("list_public_content", Read, "What people can open without signing in.", none()),
        ("delete_plugin", Destructive, "Remove a plugin and what it installed.", uid()),
        ("update_plugin_view_config", Write, "Merge settings into one plugin view, such as its list layout.",
            object(&[("uid!", text()), ("view_id!", text()), ("patch!", map())])),
        // Settings
        ("get_appearance", Read, "The chosen theme and design. On-device data only.", none()),
        ("set_appearance", Write, "Choose the theme or design. On-device data only.",
            object(&[("theme", text()), ("design", text())])),
        ("list_credential_kinds", Read, "Kinds of credential and connection, and their fields.", none()),
        ("list_credentials", Read, "Credentials and connections. Secrets are not returned.", none()),
        ("create_credential", Write, "Store a credential or connection.", object(&credential())),
        ("update_credential", Destructive, "Change a credential. Omitted fields and secrets are kept.", with_id(credential())),
        ("delete_credential", Destructive, "Delete a credential.", id()),
        ("refresh_credential", Write, "Renew an OAuth 2 access token now.", id()),
        ("list_variables", Read, "Workspace variables. Secret values are not returned.", none()),
        ("create_variable", Write, "Add a variable.", object(&variable())),
        ("update_variable", Destructive, "Change a variable. Omitted fields are kept.", with_id(variable())),
        ("delete_variable", Destructive, "Delete a variable.", id()),
        ("get_encryption_status", Read, "Which master key protects stored secrets.", none()),
        ("rotate_encryption_key", Destructive,
            "Replace the master key and re-seal every secret. Restart other programs using this store afterwards.", none()),
        ("list_ai_providers", Read, "Configured AI providers. Keys are not returned.", none()),
        ("create_ai_provider", Write, "Add an AI provider.", object(&provider())),
        ("update_ai_provider", Destructive, "Change an AI provider. Omitted fields and the key are kept.", with_id(provider())),
        ("delete_ai_provider", Destructive, "Delete an AI provider.", id()),
        // Users
        ("list_users", Read, "User accounts.", none()),
        ("create_user", Write, "Add a user. A password needs at least 12 characters.", object(&user())),
        ("update_user", Destructive, "Change a user. Omitted fields are kept.", with_id(user())),
        ("delete_user", Destructive, "Delete a user.", id()),
    ];
    list.into_iter()
        .map(|(name, access, description, schema)| Tool { name, access, scope: scope_of(name, access), description, schema })
        .collect()
}

type Reply = Result<Value, String>;

struct Args(Value);

impl Args {
    fn get<T: DeserializeOwned>(&self, name: &str) -> Result<T, String> {
        serde_json::from_value(self.0[name].clone()).map_err(|error| match self.0.get(name) {
            None => format!("`{name}` is required."),
            Some(_) => format!("`{name}`: {error}"),
        })
    }
    fn text(&self, name: &str) -> Result<String, String> {
        self.get(name)
    }
    fn id(&self) -> Result<i32, String> {
        self.get("id")
    }
    /// The arguments read as a whole record.
    fn all<T: DeserializeOwned>(&self) -> Result<T, String> {
        serde_json::from_value(self.0.clone()).map_err(|error| error.to_string())
    }
    /// The arguments laid over what is stored, so that what was left out stays as it is.
    fn over<T: DeserializeOwned>(&self, current: impl Serialize) -> Result<T, String> {
        let mut merged = serde_json::to_value(current).map_err(|error| error.to_string())?;
        if let (Some(target), Some(changes)) = (merged.as_object_mut(), self.0.as_object()) {
            for (key, value) in changes {
                match (target.get_mut(key), value) {
                    // Labels merge list by list.
                    (Some(Value::Object(old)), Value::Object(new)) if key == "labels" => old.extend(new.clone()),
                    _ => {
                        target.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        serde_json::from_value(merged).map_err(|error| error.to_string())
    }
}

fn json_of(value: impl Serialize) -> Reply {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

fn done() -> Reply {
    Ok(json!({ "ok": true }))
}

/// A record as JSON without the named fields, which are too large for a list.
fn without(value: impl Serialize, fields: &[&str]) -> Reply {
    let mut value = json_of(value)?;
    if let Some(map) = value.as_object_mut() {
        for field in fields {
            map.remove(*field);
        }
    }
    Ok(value)
}

fn found<T>(items: Vec<T>, matches: impl Fn(&T) -> bool, what: &str) -> Result<T, String> {
    items.into_iter().find(matches).ok_or_else(|| format!("No {what} has that id."))
}

fn draft_of(workflow: Workflow) -> WorkflowDraft {
    WorkflowDraft {
        name: workflow.name,
        description: workflow.description,
        active: workflow.active,
        version: workflow.version,
        definition_json: workflow.definition_json,
    }
}

/// The package to install: given outright, or read from a file or a plugin folder.
fn package(args: &Args) -> Reply {
    if !args.0["package"].is_null() {
        return Ok(args.0["package"].clone());
    }
    let path = std::path::PathBuf::from(args.text("path").map_err(|_| "Give a `package` or a `path`.".to_owned())?);
    let raw = if path.is_dir() {
        read_plugin_folder(&path)?
    } else {
        std::fs::read_to_string(&path).map_err(|error| format!("Couldn’t read {}: {error}", path.display()))?
    };
    serde_json::from_str(&raw).map_err(|error| format!("The package isn’t JSON: {error}"))
}

fn local_only(backend: &dyn Backend) -> Result<(), String> {
    match backend.kind() {
        BackendKind::Local => Ok(()),
        BackendKind::Remote => Err("Appearance is kept by each browser; a server has none to read or change.".into()),
    }
}

pub(crate) async fn call(backend: &dyn Backend, name: &str, arguments: Value) -> Reply {
    let args = Args(arguments);
    let fail = |error: ferrisflow_client::BackendError| error.message().to_owned();
    match name {
        "session" => Ok(json!({
            "data": if backend.kind() == BackendKind::Local { "this device" } else { "server" },
            "principal": backend.session().await.map_err(fail)?,
        })),
        "list_workflows" => {
            let query: ListQuery = args.all()?;
            let page = backend.list_workflows(&query).await.map_err(fail)?;
            let items = page.items.into_iter().map(|w| without(w, &["definition_json"])).collect::<Result<Vec<_>, _>>()?;
            Ok(json!({ "total": page.total, "items": items }))
        }
        "get_workflow" => json_of(backend.workflow(args.id()?).await.map_err(fail)?),
        "create_workflow" => {
            let draft: WorkflowDraft = args.over(json!({ "active": false, "version": 1, "description": null }))?;
            json_of(backend.create_workflow(&draft).await.map_err(fail)?)
        }
        "update_workflow" => {
            let id = args.id()?;
            let current = draft_of(backend.workflow(id).await.map_err(fail)?);
            json_of(backend.update_workflow(id, &args.over(current)?).await.map_err(fail)?)
        }
        "delete_workflow" => {
            backend.delete_workflow(args.id()?).await.map_err(fail)?;
            done()
        }
        "list_workflow_revisions" => json_of(backend.workflow_revisions(args.id()?).await.map_err(fail)?),
        "get_workflow_revision" => {
            json_of(backend.workflow_revision(args.id()?, args.get("revision")?).await.map_err(fail)?)
        }
        "restore_workflow_revision" => {
            json_of(backend.restore_workflow_revision(args.id()?, args.get("revision")?).await.map_err(fail)?)
        }
        "list_deleted_workflows" => {
            let deleted = backend.deleted_workflows().await.map_err(fail)?;
            let items = deleted.into_iter().map(|w| without(w, &["definition_json"])).collect::<Result<Vec<_>, _>>()?;
            Ok(Value::Array(items))
        }
        "recover_workflow" => json_of(backend.recover_workflow(args.id()?).await.map_err(fail)?),
        "purge_workflow" => {
            backend.purge_workflow(args.id()?).await.map_err(fail)?;
            done()
        }
        "duplicate_workflow" => {
            let mut draft = draft_of(backend.workflow(args.id()?).await.map_err(fail)?);
            draft.name = format!("Copy of {}", draft.name);
            draft.active = false;
            json_of(backend.create_workflow(&draft).await.map_err(fail)?)
        }
        "import_workflow" => {
            let raw = match args.0["url"].as_str() {
                Some(url) => backend.fetch_workflow_url(url).await.map_err(fail)?,
                None => args.text("text").map_err(|_| "Give the workflow as `text` or a `url`.".to_owned())?,
            };
            let imported = transfer::parse_workflow(&raw)?;
            let draft = WorkflowDraft {
                name: imported.name,
                description: imported.description,
                active: false,
                version: imported.version,
                definition_json: imported.definition_json,
            };
            json_of(backend.create_workflow(&draft).await.map_err(fail)?)
        }
        "export_workflow" => {
            let definition = backend.workflow(args.id()?).await.map_err(fail)?.definition_json;
            Ok(Value::String(match args.0["format"].as_str() {
                Some("yaml") => transfer::to_yaml(&definition),
                _ => definition,
            }))
        }
        "validate_workflow" => json_of(backend.validate_workflow(&args.text("definition_json")?).await.map_err(fail)?),
        "run_workflow" => {
            json_of(backend.run_workflow(args.id()?, args.get("input")?).await.map_err(fail)?)
        }
        "run_definition" => {
            let definition = args.text("definition_json")?;
            json_of(backend.run_definition(&definition, args.get("input")?).await.map_err(fail)?)
        }
        "next_runs" => {
            let count = args.get::<Option<usize>>("count")?.unwrap_or(5);
            json_of(backend.next_runs(args.id()?, count).await.map_err(fail)?)
        }
        "workflow_assistant" => {
            let history = args.get::<Option<Vec<ChatTurn>>>("history")?.unwrap_or_default();
            let reply = backend
                .workflow_chat(&args.text("prompt")?, &args.text("definition_json")?, &history)
                .await
                .map_err(fail)?;
            json_of(reply)
        }
        "list_executions" => {
            let workflow = args.get::<Option<i32>>("workflow_id")?;
            let status = args.get::<Option<String>>("status")?;
            let limit = args.get::<Option<usize>>("limit")?.unwrap_or(20);
            let runs = backend.executions().await.map_err(fail)?;
            let items = runs
                .into_iter()
                .filter(|run| workflow.is_none() || run.workflow_id == workflow)
                .filter(|run| status.as_ref().is_none_or(|status| &run.status == status))
                .take(limit)
                .map(|run| without(run, &["logs", "input_json", "output_json"]))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Value::Array(items))
        }
        "get_execution" => {
            let id = args.id()?;
            json_of(found(backend.executions().await.map_err(fail)?, |run| run.id == id, "recent run")?)
        }
        "count_unacknowledged_failures" => json_of(backend.unacknowledged_failures().await.map_err(fail)?),
        "acknowledge_execution" => {
            backend.acknowledge_execution(args.id()?).await.map_err(fail)?;
            done()
        }
        "read_data" => {
            let path = args.text("path")?;
            let allowed = ["/api/content-type-registry", "/api/content/"].iter().any(|prefix| path.starts_with(prefix));
            if !allowed || path.contains("..") || path.contains('%') {
                return Err("`path` must be under /api/content-type-registry or /api/content/.".into());
            }
            backend.api_get(&path).await.map_err(fail)
        }
        "call_api" => {
            let path = args.text("path")?;
            if !path.starts_with("/api/") {
                return Err("`path` must start with /api/.".into());
            }
            let body = args.0.get("body");
            backend.api_call(&args.text("method")?, &path, body).await.map_err(fail)
        }
        "list_database_tables" => json_of(backend.database_tables().await.map_err(fail)?),
        "get_table_records" => {
            let offset = args.get::<Option<usize>>("offset")?.unwrap_or(0);
            let limit = args.get::<Option<usize>>("limit")?.unwrap_or(100);
            let records = backend.table_records(&args.text("table")?).await.map_err(fail)?;
            let total = records.rows.len();
            let rows: Vec<_> = records.rows.into_iter().skip(offset).take(limit).collect();
            Ok(json!({ "columns": records.columns, "total": total, "rows": rows }))
        }
        "wait_for_database_event" => {
            json_of(backend.listen_for_database_event(&args.text("table")?).await.map_err(fail)?)
        }
        "list_views" => json_of(backend.content_views().await.map_err(fail)?),
        "get_view" => backend.content_view_document(args.get("record_id")?).await.map_err(fail),
        "create_view" => {
            backend.create_content_view(&args.text("content_type")?, &args.get("document")?).await.map_err(fail)?;
            done()
        }
        "update_view" => {
            backend
                .update_content_view(&args.text("content_type")?, &args.text("view_id")?, &args.get("document")?)
                .await
                .map_err(fail)?;
            done()
        }
        "delete_view" => {
            backend.delete_content_view(&args.text("content_type")?, &args.text("view_id")?).await.map_err(fail)?;
            done()
        }
        "run_view_workflow" => {
            let request = args.get::<Option<Value>>("request")?.unwrap_or_else(|| json!({}));
            backend
                .execute_content_view_workflow(
                    &args.text("content_type")?, &args.text("view_id")?, &args.text("slot")?, &request,
                )
                .await
                .map_err(fail)
        }
        "list_plugins" => {
            let plugins = backend.plugins().await.map_err(fail)?;
            let items = plugins.into_iter().map(|p| without(p, &["manifest", "files"])).collect::<Result<Vec<_>, _>>()?;
            Ok(Value::Array(items))
        }
        "get_plugin" => json_of(backend.plugin(&args.text("uid")?).await.map_err(fail)?),
        "list_plugin_menu_items" => json_of(backend.plugin_menu_items().await.map_err(fail)?),
        "install_plugin" => {
            let plugin = match args.0["url"].as_str() {
                Some(url) => backend.import_plugin_url(url).await,
                None => backend.install_plugin(&package(&args)?).await,
            };
            without(plugin.map_err(fail)?, &["manifest", "files"])
        }
        "update_plugin" => {
            let plugin = backend.update_plugin(&args.text("uid")?, &package(&args)?).await.map_err(fail)?;
            without(plugin, &["manifest", "files"])
        }
        "list_public_content" => json_of(backend.public_content().await.map_err(fail)?),
        "set_plugin_public" => {
            let plugin = backend.set_plugin_public(&args.text("uid")?, args.get("public")?).await.map_err(fail)?;
            without(plugin, &["manifest", "files"])
        }
        "set_plugin_enabled" => {
            let plugin = backend.set_plugin_enabled(&args.text("uid")?, args.get("enabled")?).await.map_err(fail)?;
            without(plugin, &["manifest", "files"])
        }
        "delete_plugin" => {
            backend.delete_plugin(&args.text("uid")?).await.map_err(fail)?;
            done()
        }
        "update_plugin_view_config" => backend
            .update_plugin_view_config(&args.text("uid")?, &args.text("view_id")?, &args.get("patch")?)
            .await
            .map_err(fail),
        "get_appearance" => {
            local_only(backend)?;
            Ok(json!({
                "theme": backend.preference(THEME_PREFERENCE).await.map_err(fail)?,
                "design": backend.preference(DESIGN_PREFERENCE).await.map_err(fail)?,
            }))
        }
        "set_appearance" => {
            local_only(backend)?;
            for (key, name) in [(THEME_PREFERENCE, "theme"), (DESIGN_PREFERENCE, "design")] {
                if let Some(value) = args.get::<Option<String>>(name)? {
                    backend.set_preference(key, &value).await.map_err(fail)?;
                }
            }
            done()
        }
        "list_credential_kinds" => json_of(backend.credential_kinds().await.map_err(fail)?),
        "list_credentials" => json_of(backend.credentials().await.map_err(fail)?),
        "create_credential" => {
            let draft: CredentialDraft = args.all()?;
            json_of(backend.create_credential(&draft).await.map_err(fail)?)
        }
        "update_credential" => {
            let id = args.id()?;
            let now = found(backend.credentials().await.map_err(fail)?, |c| c.id == id, "credential")?;
            // Fields are left to the store, which keeps the ones not sent.
            let draft: CredentialDraft = args.over(json!({
                "name": now.name, "kind": now.kind, "description": now.description,
                "scope": now.scope, "scope_target": now.scope_target, "labels": now.labels,
            }))?;
            json_of(backend.update_credential(id, &draft).await.map_err(fail)?)
        }
        "delete_credential" => {
            backend.delete_credential(args.id()?).await.map_err(fail)?;
            done()
        }
        "refresh_credential" => json_of(backend.refresh_credential(args.id()?).await.map_err(fail)?),
        "list_variables" => json_of(backend.variables().await.map_err(fail)?),
        "create_variable" => {
            let draft: VariableDraft = args.all()?;
            json_of(backend.create_variable(&draft).await.map_err(fail)?)
        }
        "update_variable" => {
            let id = args.id()?;
            let now = found(backend.variables().await.map_err(fail)?, |v| v.id == id, "variable")?;
            let draft: VariableDraft = args.over(json!({
                "name": now.name, "value": null, "secret": now.secret,
                "description": now.description, "labels": now.labels,
            }))?;
            json_of(backend.update_variable(id, &draft).await.map_err(fail)?)
        }
        "delete_variable" => {
            backend.delete_variable(args.id()?).await.map_err(fail)?;
            done()
        }
        "get_encryption_status" => json_of(backend.encryption_status().await.map_err(fail)?),
        "rotate_encryption_key" => json_of(backend.rotate_encryption_key().await.map_err(fail)?),
        "list_ai_providers" => json_of(backend.ai_providers().await.map_err(fail)?),
        "create_ai_provider" => {
            let draft: AiProviderDraft = args.all()?;
            json_of(backend.create_ai_provider(&draft).await.map_err(fail)?)
        }
        "update_ai_provider" => {
            let id = args.id()?;
            let now = found(backend.ai_providers().await.map_err(fail)?, |p| p.id == id, "AI provider")?;
            let draft: AiProviderDraft = args.over(now)?;
            json_of(backend.update_ai_provider(id, &draft).await.map_err(fail)?)
        }
        "delete_ai_provider" => {
            backend.delete_ai_provider(args.id()?).await.map_err(fail)?;
            done()
        }
        "list_users" => json_of(backend.users().await.map_err(fail)?),
        "create_user" => {
            let draft: UserDraft = args.all()?;
            json_of(backend.create_user(&draft).await.map_err(fail)?)
        }
        "update_user" => {
            let id = args.id()?;
            let now = found(backend.users().await.map_err(fail)?, |u| u.id == id, "user")?;
            let draft: UserDraft = args.over(now)?;
            json_of(backend.update_user(id, &draft).await.map_err(fail)?)
        }
        "delete_user" => {
            backend.delete_user(args.id()?).await.map_err(fail)?;
            done()
        }
        _ => Err(format!("Unknown tool `{name}`.")),
    }
}
