//! Workflow definitions, executions and database tooling.

use crate::{
    Core, CoreError, CoreResult,
    models::{
        execution::{
            ActiveModel as ExecutionActiveModel, Column as ExecutionColumn,
            Entity as ExecutionEntity, Model as ExecutionModel,
        },
        workflow::{Column, Entity, Model, WorkflowCreate, WorkflowResponse, WorkflowUpdate},
    },
    ows::{normalize_ows_json, parse_ows_document},
    primitives,
    services::{
        ListQuery, MAX_PAGE_SIZE, Page,
        workflow_history::{self, Change},
        secrets::{RUN_ERROR, RUN_INPUT, RUN_LOGS, RUN_OUTPUT, redact_text, redact_value},
    },
    table_records::{self, ImportOutcome, ImportRequest},
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, EntityTrait, IntoActiveModel, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect, Set, TransactionTrait,
    sea_query::{Alias, Expr, Func},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};
use validator::Validate;

/// Most recent executions returned by [`Workflows::executions`].
const EXECUTION_HISTORY_LIMIT: u64 = 500;

/// A request to run a workflow definition, saved or not.
#[derive(Debug, Deserialize)]
pub struct ExecuteRequest {
    pub definition_json: String,
    #[serde(default)]
    pub input: Option<Value>,
    #[serde(default)]
    pub workflow_id: Option<i32>,
    #[serde(default)]
    pub workflow_name: Option<String>,
}

/// Whether a run joins the history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RunMode {
    Recorded,
    /// For visitors reading public content: anyone could fill the history with those.
    Unrecorded,
}

/// What running a definition produced.
struct Finished {
    runtime_execution_id: Option<String>,
    success: bool,
    output: Option<Value>,
    error: Option<String>,
    task_order: Vec<String>,
}

/// One step of a finished execution.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ExecutionStepResponse {
    pub name: String,
    pub status: String,
    pub duration_ms: Option<i64>,
    pub input_json: Option<String>,
    pub output_json: Option<String>,
}

/// A stored execution with its step log.
#[derive(Debug, Serialize)]
pub struct ExecutionResponse {
    pub id: i32,
    pub execution_id: String,
    pub workflow_id: Option<i32>,
    pub workflow_name: String,
    pub status: String,
    pub started_at: chrono::NaiveDateTime,
    pub finished_at: Option<chrono::NaiveDateTime>,
    pub duration_ms: Option<i64>,
    pub input_json: String,
    pub output_json: Option<String>,
    pub error: Option<String>,
    pub logs: Vec<ExecutionStepResponse>,
    /// When someone opened this run. Failed runs stay pinned on Home until then.
    pub acknowledged_at: Option<chrono::NaiveDateTime>,
}

impl ExecutionResponse {
    /// A stored run, with its sealed text opened.
    fn open(core: &Core, model: ExecutionModel) -> Self {
        let secrets = core.secrets();
        let id = model.id;
        let open = |column: &str, stored: String| secrets.open_run_text(column, id, stored);
        let model = ExecutionModel {
            input_json: open(RUN_INPUT, model.input_json),
            output_json: model.output_json.map(|stored| open(RUN_OUTPUT, stored)),
            error: model.error.map(|stored| open(RUN_ERROR, stored)),
            logs_json: open(RUN_LOGS, model.logs_json),
            ..model
        };
        Self::from(model)
    }
}

impl From<ExecutionModel> for ExecutionResponse {
    fn from(model: ExecutionModel) -> Self {
        Self {
            id: model.id,
            execution_id: model.id.to_string(),
            workflow_id: model.workflow_id,
            workflow_name: model.workflow_name,
            status: model.status,
            started_at: model.started_at,
            finished_at: model.finished_at,
            duration_ms: model.duration_ms,
            input_json: model.input_json,
            output_json: model.output_json,
            error: model.error,
            logs: serde_json::from_str(&model.logs_json).unwrap_or_default(),
            acknowledged_at: model.acknowledged_at,
        }
    }
}

/// A saved workflow that exposes itself as a REST route, plus the matched path parameters.
pub struct RestCall {
    pub method: String,
    pub path: String,
    pub query: Option<String>,
    pub headers: serde_json::Map<String, Value>,
    pub body: Value,
}

pub struct RestRoute {
    pub workflow: Model,
    pub params: HashMap<String, String>,
}

/// Service wrapper over the workflow tables.
pub struct Workflows<'a> {
    pub(super) core: &'a Core,
}

impl<'a> Workflows<'a> {
    /// The text of a workflow definition at an HTTPS address, for importing it. Private addresses,
    /// redirects and documents over 2 MiB are refused. The caller parses and validates the text.
    pub async fn fetch_definition(&self, url: &str) -> CoreResult<String> {
        super::plugin_packages::fetch_remote_text(url.trim(), "Workflow").await
    }

    pub(crate) fn new(core: &'a Core) -> Self {
        Self { core }
    }

    /// List workflows, newest settings first by id unless `query.sort` says otherwise.
    pub async fn list(&self, query: &ListQuery) -> CoreResult<Page<WorkflowResponse>> {
        let page_size = query.page_size.clamp(1, MAX_PAGE_SIZE);
        let offset = query.page.max(1).saturating_sub(1) * page_size;
        let mut select = Entity::find();
        if let Some(search) = query.search.as_deref() {
            // A search matches the name or the id, so people can paste an id from a link.
            let id_text = Func::cast_as(Expr::col(Column::Id), Alias::new("text"));
            select = select.filter(
                Condition::any()
                    .add(Column::Name.contains(search))
                    .add(sea_orm::sea_query::ExprTrait::like(id_text, format!("%{search}%"))),
            );
        }
        if let Some(source) = query.source.as_deref() {
            let plugin = match self.core.db.get_database_backend() {
                sea_orm::DatabaseBackend::Postgres => {
                    "COALESCE(definition_json::jsonb #>> '{document,metadata,ferrisflow,plugin}', '')"
                }
                _ => {
                    "CASE WHEN json_valid(definition_json) \
                     THEN COALESCE(json_extract(definition_json, '$.document.metadata.ferrisflow.plugin'), '') ELSE '' END"
                }
            };
            select = select.filter(sea_orm::sea_query::ExprTrait::eq(Expr::cust(plugin), source));
        }
        let total = select.clone().count(&self.core.db).await?;
        let column = match query.sort.as_deref() {
            Some("name") => Column::Name,
            Some("active") => Column::Active,
            Some("definition_json") => Column::DefinitionJson,
            Some("description") => Column::Description,
            Some("version") => Column::Version,
            Some("created_at") => Column::CreatedAt,
            Some("last_updated") => Column::LastUpdated,
            _ => Column::Id,
        };
        select = if query.order.as_deref() == Some("desc") {
            select.order_by_desc(column)
        } else {
            select.order_by_asc(column)
        };
        let models = select
            .order_by_asc(Column::Id)
            .limit(page_size)
            .offset(offset)
            .all(&self.core.db)
            .await?;
        Ok(Page { items: models.into_iter().map(Into::into).collect(), total, offset })
    }

    /// Load one workflow.
    pub async fn get(&self, id: i32) -> CoreResult<WorkflowResponse> {
        Ok(self.load(id).await?.into())
    }

    /// Validate, normalise and store a new workflow.
    pub async fn create(&self, mut input: WorkflowCreate) -> CoreResult<WorkflowResponse> {
        input.validate()?;
        input.definition_json = normalize_definition(&input.definition_json)?;
        let transaction = self.core.db.begin().await?;
        let model = input.into_active_model().insert(&transaction).await?;
        workflow_history::record(&transaction, &model, Change::Created, None).await?;
        transaction.commit().await?;
        self.reconcile_triggers().await?;
        Ok(model.into())
    }

    /// Validate, normalise and replace a stored workflow.
    pub async fn update(&self, id: i32, mut input: WorkflowUpdate) -> CoreResult<WorkflowResponse> {
        input.validate()?;
        input.definition_json = normalize_definition(&input.definition_json)?;
        let transaction = self.core.db.begin().await?;
        let current = workflow_history::load_for_change(&transaction, id).await?.ok_or_else(not_found)?;
        // Something other than this service may have changed it since the last revision.
        workflow_history::record(&transaction, &current, Change::Updated, None).await?;
        let mut active = input.into_active_model();
        active.id = Set(id);
        let model = active.update(&transaction).await?;
        workflow_history::record(&transaction, &model, Change::Updated, None).await?;
        transaction.commit().await?;
        self.reconcile_triggers().await?;
        Ok(model.into())
    }

    /// Delete a workflow. Its history stays, so [`Workflows::recover`] can bring it back.
    pub async fn delete(&self, id: i32) -> CoreResult<()> {
        let transaction = self.core.db.begin().await?;
        let current = workflow_history::load_for_change(&transaction, id).await?.ok_or_else(not_found)?;
        workflow_history::record(&transaction, &current, Change::Deleted, None).await?;
        current.into_active_model().delete(&transaction).await?;
        transaction.commit().await?;
        self.reconcile_triggers().await
    }

    /// Check a definition without storing it. Always succeeds; `valid` reports the outcome.
    pub fn validate(&self, definition_json: &str) -> Value {
        match parse_ows_document(definition_json) {
            Ok(definition) => json!({ "valid": true, "definition": definition }),
            Err(error) => json!({ "valid": false, "errors": [{ "message": error }] }),
        }
    }

    /// Recent executions, newest first.
    pub async fn executions(&self) -> CoreResult<Vec<ExecutionResponse>> {
        let models = ExecutionEntity::find()
            .order_by_desc(ExecutionColumn::StartedAt)
            .limit(EXECUTION_HISTORY_LIMIT)
            .all(&self.core.db)
            .await?;
        Ok(models.into_iter().map(|model| ExecutionResponse::open(self.core, model)).collect())
    }

    /// Marks a run as seen, so a failed one stops being pinned on Home. Repeated calls keep the
    /// first time it was opened.
    pub async fn acknowledge_execution(&self, id: i32) -> CoreResult<ExecutionResponse> {
        let model = ExecutionEntity::find_by_id(id)
            .one(&self.core.db)
            .await?
            .ok_or_else(|| CoreError::NotFound("execution not found".to_owned()))?;
        if model.acknowledged_at.is_some() {
            return Ok(ExecutionResponse::open(self.core, model));
        }
        let mut active = model.into_active_model();
        active.acknowledged_at = Set(Some(chrono::Utc::now().naive_utc()));
        Ok(ExecutionResponse::open(self.core, active.update(&self.core.db).await?))
    }

    /// How many failed runs nobody has opened yet.
    pub async fn unacknowledged_failure_count(&self) -> CoreResult<u64> {
        Ok(ExecutionEntity::find()
            .filter(ExecutionColumn::Status.eq("failed"))
            .filter(ExecutionColumn::AcknowledgedAt.is_null())
            .count(&self.core.db)
            .await?)
    }

    /// The next `count` times a saved workflow's schedule fires.
    pub async fn next_runs(&self, id: i32, count: usize) -> CoreResult<crate::workflow_schedules::NextRuns> {
        let workflow = self.load(id).await?;
        let definition: Value = serde_json::from_str(&normalize_ows_json(&workflow.definition_json)?)
            .map_err(|error| CoreError::Invalid(format!("the stored definition is not JSON: {error}")))?;
        crate::workflow_schedules::next_runs(&definition, chrono::Utc::now().timestamp(), count)
    }

    /// Run a saved workflow by id.
    pub async fn run_saved(&self, id: i32, input: Option<Value>) -> CoreResult<Value> {
        let workflow = self.load(id).await?;
        self.run(ExecuteRequest {
            definition_json: workflow.definition_json,
            input,
            workflow_id: Some(workflow.id),
            workflow_name: Some(workflow.name),
        })
        .await
    }

    /// Find the single active workflow that exposes `method` + `path` as a REST route.
    pub async fn find_rest_route(&self, method: &str, path: &str) -> CoreResult<RestRoute> {
        let workflows =
            Entity::find().filter(Column::Active.eq(true)).all(&self.core.db).await?;
        let mut matches = workflows
            .into_iter()
            .filter_map(|workflow| {
                let definition = serde_json::from_str::<Value>(&workflow.definition_json).ok()?;
                let exposure = definition.get("document")?.get("metadata")?.get("rest_api")?;
                let enabled = exposure.get("enabled").and_then(Value::as_bool).unwrap_or(false);
                let method_matches = exposure
                    .get("method")
                    .and_then(Value::as_str)
                    .is_some_and(|value| value.eq_ignore_ascii_case(method));
                let params = match_rest_path(exposure.get("path").and_then(Value::as_str)?, path)?;
                (enabled && method_matches).then_some(RestRoute { workflow, params })
            })
            .collect::<Vec<_>>();
        match matches.len() {
            0 => Err(CoreError::NotFound("no active workflow exposes this REST route".to_owned())),
            1 => Ok(matches.remove(0)),
            _ => Err(CoreError::Conflict(
                "multiple active workflows expose this REST route".to_owned(),
            )),
        }
    }

    /// Answer an HTTP-style call with the workflow that exposes its route, and record the execution.
    pub async fn call_rest(&self, call: RestCall) -> CoreResult<Value> {
        let method = call.method.to_ascii_uppercase();
        let route = self.find_rest_route(&method, &call.path).await?;
        self.run(ExecuteRequest {
            definition_json: route.workflow.definition_json,
            input: Some(json!({"request": {
                "method": method, "path": call.path, "params": route.params,
                "query": call.query, "headers": call.headers, "body": call.body,
            }})),
            workflow_id: Some(route.workflow.id),
            workflow_name: Some(route.workflow.name),
        })
        .await
    }

    /// Runs a definition, recording it in the history or not. Both answer with `success`, `output`
    /// and `error`; a recorded run says more.
    pub(super) async fn run_as(&self, request: ExecuteRequest, mode: RunMode) -> CoreResult<Value> {
        match mode {
            RunMode::Recorded => self.run(request).await,
            RunMode::Unrecorded => {
                let input = request.input.unwrap_or_else(|| json!({}));
                let run = self.execute(&request.definition_json, &input).await;
                if let Some(error) = &run.error {
                    tracing::warn!(workflow_id = ?request.workflow_id, %error, "a public workflow run failed");
                }
                Ok(json!({ "success": run.success, "output": run.output, "error": run.error }))
            }
        }
    }

    /// Execute a workflow definition and record the execution.
    pub async fn run(&self, request: ExecuteRequest) -> CoreResult<Value> {
        let db = &self.core.db;
        let input = request.input.unwrap_or_else(|| json!({}));
        let workflow_name = request
            .workflow_name
            .clone()
            .or_else(|| {
                serde_json::from_str::<Value>(&request.definition_json)
                    .ok()
                    .and_then(|value| value.get("document")?.get("name")?.as_str().map(str::to_owned))
            })
            .unwrap_or_else(|| "Workflow".to_string());
        let started_at = chrono::Utc::now().naive_utc();
        let input_json = serde_json::to_string(&input).unwrap_or_else(|_| "{}".to_string());
        let execution = ExecutionActiveModel {
            id: sea_orm::NotSet,
            workflow_id: Set(request.workflow_id),
            workflow_name: Set(workflow_name.clone()),
            status: Set("running".to_string()),
            started_at: Set(started_at),
            finished_at: Set(None),
            duration_ms: Set(None),
            input_json: Set(input_json.clone()),
            output_json: Set(None),
            error: Set(None),
            definition_json: Set(request.definition_json.clone()),
            logs_json: Set("[]".to_string()),
            acknowledged_at: Set(None),
        }
        .insert(db)
        .await?;
        // The seal is bound to the run's id, so the input is sealed now that there is one.
        let sealed_input = self.core.secrets().seal_run_text(RUN_INPUT, execution.id, input_json.clone());
        if sealed_input != input_json {
            let mut active = execution.clone().into_active_model();
            active.input_json = Set(sealed_input);
            active.update(db).await?;
        }
        let clock = std::time::Instant::now();

        let Finished { runtime_execution_id, success, output, error, task_order } =
            self.execute(&request.definition_json, &input).await;
        let finished_at = chrono::Utc::now().naive_utc();
        let duration_ms = i64::try_from(clock.elapsed().as_millis()).unwrap_or(i64::MAX);
        let output_json = output.as_ref().and_then(|value| serde_json::to_string(value).ok());
        let stored = self.core.secrets();
        let logs = task_order
            .iter()
            .enumerate()
            .map(|(index, name)| ExecutionStepResponse {
                name: name.clone(),
                status: if success || index + 1 < task_order.len() { "succeeded" } else { "failed" }
                    .to_string(),
                duration_ms: None,
                input_json: (index == 0).then(|| input_json.clone()),
                output_json: (index + 1 == task_order.len()).then(|| output_json.clone()).flatten(),
            })
            .collect::<Vec<_>>();

        let status = if success { "succeeded" } else { "failed" };
        let mut active = execution.clone().into_active_model();
        active.status = Set(status.to_string());
        active.finished_at = Set(Some(finished_at));
        active.duration_ms = Set(Some(duration_ms));
        active.output_json = Set(output_json.map(|text| stored.seal_run_text(RUN_OUTPUT, execution.id, text)));
        active.error = Set(error.clone().map(|text| stored.seal_run_text(RUN_ERROR, execution.id, text)));
        active.logs_json = Set(stored.seal_run_text(
            RUN_LOGS,
            execution.id,
            serde_json::to_string(&logs).unwrap_or_else(|_| "[]".to_string()),
        ));
        active.update(db).await?;

        Ok(json!({
            "success": success,
            "id": execution.id,
            "execution_id": runtime_execution_id.unwrap_or_else(|| execution.id.to_string()),
            "workflow_id": request.workflow_id,
            "workflow_name": workflow_name,
            "status": status,
            "started_at": started_at,
            "duration_ms": duration_ms,
            "input": input,
            "output": output,
            "error": error,
            "logs": logs,
        }))
    }

    /// Runs a definition without touching the history. Secrets are already taken out of the result.
    async fn execute(&self, definition_json: &str, input: &Value) -> Finished {
        let db = &self.core.db;
        // The runtime's database node holds only a weak reference, so this handle must outlive the run.
        let database = Arc::new(db.clone());
        let result = async {
            let (runtime, secrets, root) = primitives::runtime_with_secrets(
                database.clone(),
                serde_json::from_str(&normalize_ows_json(definition_json)?)
                    .map_err(|error| error.to_string())?,
                async |declared| {
                    self.core.secrets().resolve_for(&declared).await.map_err(|error| error.to_string())
                },
            )
            .await?;
            let definition = parse_ows_document(&root.to_string())?;
            let workflow = runtime
                .register_definition(&definition)
                .map_err(|error| format!("could not compile OWS workflow: {error}"))?;
            let handle = runtime
                .execute(workflow, input.clone())
                .await
                .map_err(|error| format!("could not start OWS execution: {error}"))?;
            let runtime_execution_id = handle.execution_id.clone();
            let outcome = match handle.wait().await {
                Ok(output) => (true, Some(output), None),
                Err(error) => (
                    false,
                    None,
                    Some(match error.problem.detail.as_deref() {
                        Some(detail) if !detail.is_empty() => format!("{error}: {detail}"),
                        _ => error.to_string(),
                    }),
                ),
            };
            Ok::<_, String>((
                runtime_execution_id,
                outcome,
                runtime.take_task_order(),
                secrets,
            ))
        }
        .await;

        let (runtime_execution_id, success, mut output, mut error, task_order, secret_values) =
            match result {
                Ok((runtime_id, (success, output, error), task_order, secrets)) => {
                    (Some(runtime_id), success, output, error, task_order, secrets)
                }
                Err(error) => (None, false, None, Some(error), Vec::new(), Vec::new()),
            };
        // Whatever a run opened from the vault must not reach the stored run, the log or the reply.
        if let Some(output) = output.as_mut() {
            redact_value(output, &secret_values);
        }
        if let Some(text) = error.as_deref().and_then(|text| redact_text(text, &secret_values)) {
            error = Some(text);
        }
        Finished { runtime_execution_id, success, output, error, task_order }
    }

    /// Tables of the connected database, with the backend name.
    pub async fn database_tables(&self) -> CoreResult<Value> {
        let (backend, tables) = crate::db_triggers::list_tables(&self.core.db).await?;
        Ok(json!({ "backend": backend, "tables": tables }))
    }

    /// The name of `table` as SQL needs it, when the database has it. PostgreSQL lists its tables
    /// with their schema; content types name theirs without.
    async fn table_name<'t>(&self, table: &'t str) -> CoreResult<&'t str> {
        let (_, tables) = crate::db_triggers::list_tables(&self.core.db).await?;
        let name = table.strip_prefix("public.").unwrap_or(table);
        if tables.iter().any(|listed| listed.strip_prefix("public.").unwrap_or(listed) == name) {
            Ok(name)
        } else {
            Err(CoreError::NotFound("Table not found".to_owned()))
        }
    }

    /// Column names and the first rows of one table, for browsing it.
    pub async fn database_records(&self, table: &str) -> CoreResult<Value> {
        let table = self.table_name(table).await?;
        let rows = primitives::records(&self.core.db, table).await.map_err(CoreError::Invalid)?;
        let columns = primitives::columns(&self.core.db, table).await.map_err(CoreError::Invalid)?;
        let key = table_records::deletes_by(&self.core.db, table).await?;
        Ok(json!({ "columns": columns, "rows": rows, "key": key }))
    }

    /// Column names and every row of one table, for exporting it.
    pub async fn all_records(&self, table: &str) -> CoreResult<Value> {
        let table = self.table_name(table).await?;
        let columns = primitives::columns(&self.core.db, table).await.map_err(CoreError::Invalid)?;
        let rows = table_records::all(&self.core.db, table).await?;
        let key = table_records::deletes_by(&self.core.db, table).await?;
        Ok(json!({ "columns": columns, "rows": rows, "key": key }))
    }

    /// Write rows from a file into one table: all of them, or none when one is refused.
    pub async fn import_records(&self, table: &str, request: ImportRequest) -> CoreResult<ImportOutcome> {
        let table = self.table_name(table).await?;
        if !table_records::accepts_import(table) {
            return Err(CoreError::Forbidden(format!("Ferrisflow manages “{table}” itself, so it can’t be imported into.")));
        }
        table_records::import(&self.core.db, table, request).await
    }

    /// Delete one row of a table by its primary key or `id`. Only tables that take rows from a file let go of
    /// them: the others belong to a service that keeps them consistent, or hold accounts and secrets.
    pub async fn delete_record(&self, table: &str, id: &str) -> CoreResult<()> {
        let table = self.table_name(table).await?;
        if !table_records::accepts_import(table) {
            return Err(CoreError::Forbidden(format!("Ferrisflow manages “{table}” itself, so its records can’t be deleted here.")));
        }
        table_records::delete(&self.core.db, table, id).await
    }

    /// Wait for the next change event on a table.
    pub async fn listen_for_database_event(&self, table: &str) -> CoreResult<Value> {
        let (_, tables) = crate::db_triggers::list_tables(&self.core.db).await?;
        if !tables.iter().any(|name| name == table) {
            return Err(CoreError::Invalid(
                "select a table from the connected database".to_owned(),
            ));
        }
        let event = crate::db_triggers::listen_for_event(&self.core.db, table).await?;
        let timeout = event.is_none();
        Ok(json!({ "event": event, "timeout": timeout }))
    }

    async fn load(&self, id: i32) -> CoreResult<Model> {
        Entity::find_by_id(id)
            .one(&self.core.db)
            .await?
            .ok_or_else(not_found)
    }

    pub(super) async fn reconcile_triggers(&self) -> CoreResult<()> {
        crate::db_triggers::reconcile(self.core).await.map_err(|error| {
            CoreError::Internal(format!("could not configure database triggers: {error}"))
        })
    }
}

fn not_found() -> CoreError {
    CoreError::NotFound("not found".to_owned())
}

pub(super) fn normalize_definition(definition_json: &str) -> CoreResult<String> {
    normalize_ows_json(definition_json).map_err(CoreError::InvalidWorkflow)
}

fn match_rest_path(pattern: &str, path: &str) -> Option<HashMap<String, String>> {
    let pattern_parts = pattern.trim_matches('/').split('/').collect::<Vec<_>>();
    let path_parts = path.trim_matches('/').split('/').collect::<Vec<_>>();
    if pattern_parts.len() != path_parts.len() {
        return None;
    }
    let mut params = HashMap::new();
    for (pattern_part, path_part) in pattern_parts.into_iter().zip(path_parts) {
        if pattern_part.starts_with('{') && pattern_part.ends_with('}') {
            params.insert(pattern_part[1..pattern_part.len() - 1].to_owned(), path_part.to_owned());
        } else if pattern_part != path_part {
            return None;
        }
    }
    Some(params)
}

/// Hosts named by `endpoint` fields in a workflow definition, used for network allow-listing.
pub fn workflow_endpoint_hosts(definition_json: &str) -> Vec<String> {
    fn collect(value: &Value, hosts: &mut Vec<String>) {
        match value {
            Value::Object(object) => {
                for (key, value) in object {
                    if key == "endpoint"
                        && let Some(endpoint) = value.as_str()
                        && let Ok(url) = url::Url::parse(endpoint)
                        && matches!(url.scheme(), "http" | "https")
                        && let Some(host) = url.host_str()
                        && !host.is_empty()
                        && !hosts.iter().any(|existing| existing == host)
                    {
                        hosts.push(host.to_string());
                    }
                    collect(value, hosts);
                }
            }
            Value::Array(items) => items.iter().for_each(|item| collect(item, hosts)),
            _ => {}
        }
    }
    let mut hosts = Vec::new();
    if let Ok(value) = serde_json::from_str(definition_json) {
        collect(&value, &mut hosts);
    }
    hosts
}
